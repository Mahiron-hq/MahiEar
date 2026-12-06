use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use arc_swap::ArcSwap;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::catalog::{Loudness, Manifest, Track, TrackName, normalization_gains};
use crate::db::{self, CachedAnalysis, Db, DbError};
use crate::media::{MediaError, Tools};
use crate::notify::Notifier;
use crate::quiz::{LEGACY_CODE, Quiz, REGISTRY_FILE, Registry, RegistryError, Site};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    size: u64,
    modified: Option<SystemTime>,
}

type Snapshot = BTreeMap<String, Entry>;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("manifest encoding: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProblem {
    pub file: String,
    pub reason: String,
}

pub struct Library {
    pub tools: Tools,
    pub source_dir: PathBuf,
    pub data_dir: PathBuf,
    pub db: Arc<Db>,
    pub site: Arc<ArcSwap<Site>>,
    pub notifier: Notifier,
}

#[derive(Default)]
struct ScanState {
    published: Option<Snapshot>,
    pending: Option<Snapshot>,
}

impl Library {
    pub fn audio_dir(&self) -> PathBuf {
        self.data_dir.join("audio")
    }

    fn state_dir(&self, code: &str) -> PathBuf {
        self.data_dir.join("quizzes").join(code)
    }

    fn manifest_path(&self, code: &str) -> PathBuf {
        self.state_dir(code).join("manifest.json")
    }

    fn previous_path(&self, code: &str) -> PathBuf {
        self.state_dir(code).join("manifest.previous.json")
    }

    // files of the old quiz may still lie directly in the library root
    pub fn quiz_dir(&self, code: &str) -> PathBuf {
        let dir = self.source_dir.join(code);
        if code == LEGACY_CODE && !dir.is_dir() {
            return self.source_dir.clone();
        }
        dir
    }

    pub fn read_registry(&self) -> Result<Registry, RegistryError> {
        match std::fs::read(self.source_dir.join(REGISTRY_FILE)) {
            Ok(bytes) => Registry::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registry::legacy_default()),
            Err(e) => Err(RegistryError::Syntax(e.to_string())),
        }
    }

    // state of the single-quiz layout moves into the old quiz's folder
    pub fn migrate_state(&self) -> std::io::Result<()> {
        for (old, new) in [
            (
                self.data_dir.join("manifest.json"),
                self.manifest_path(LEGACY_CODE),
            ),
            (
                self.data_dir.join("manifest.previous.json"),
                self.previous_path(LEGACY_CODE),
            ),
        ] {
            if !old.is_file() {
                continue;
            }
            if new.exists() {
                std::fs::remove_file(&old)?;
                continue;
            }
            std::fs::create_dir_all(self.state_dir(LEGACY_CODE))?;
            std::fs::rename(&old, &new)?;
            tracing::info!(file = %new.display(), "moved stored set of the old quiz");
        }
        Ok(())
    }

    fn read_manifest(&self, code: &str) -> Option<Manifest> {
        let bytes = std::fs::read(self.manifest_path(code)).ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(m) => Some(m),
            Err(e) => {
                tracing::warn!(quiz = code, error = %e, "stored manifest unreadable, rebuilding");
                None
            }
        }
    }

    fn site_for(&self, registry: &Registry, current: &Site) -> Site {
        Site {
            quizzes: registry
                .quizzes
                .iter()
                .map(|info| Quiz {
                    info: info.clone(),
                    manifest: current.get(&info.code).map_or_else(
                        || {
                            Arc::new(
                                self.read_manifest(&info.code)
                                    .unwrap_or_else(Manifest::empty),
                            )
                        },
                        |q| Arc::clone(&q.manifest),
                    ),
                })
                .collect(),
        }
    }

    // reads the registry and stored sets; returns false when the registry was unusable
    pub async fn load_published(&self) -> bool {
        if let Err(e) = self.migrate_state() {
            tracing::error!(error = %e, "cannot move the stored set of the old quiz");
        }
        let (registry, ok) = match self.read_registry() {
            Ok(r) => (r, true),
            Err(e) => {
                tracing::error!(error = %e, "quiz list unusable, serving only the old quiz");
                (Registry::legacy_default(), false)
            }
        };
        let site = self.site_for(&registry, &Site::default());
        for q in &site.quizzes {
            if q.manifest.tracks.is_empty() {
                continue;
            }
            let (code, m) = (q.info.code.clone(), Arc::clone(&q.manifest));
            if let Err(e) = self
                .db
                .call(move |c| db::apply_set(c, &code, &m, unix_now()))
                .await
            {
                tracing::error!(error = %e, "cannot record the stored set");
            }
        }
        self.site.store(Arc::new(site));
        ok
    }

    async fn refresh_registry(&self) {
        let registry = match self.read_registry() {
            Ok(r) => {
                self.report_registry_error(None).await;
                r
            }
            Err(e) => {
                tracing::error!(error = %e, "quiz list unusable, keeping the previous one");
                self.report_registry_error(Some(&e)).await;
                return;
            }
        };
        let current = self.site.load_full();
        if current.registry() != registry {
            tracing::info!(quizzes = registry.quizzes.len(), "quiz list changed");
            self.site
                .store(Arc::new(self.site_for(&registry, &current)));
        }
    }

    pub async fn run(self: Arc<Self>, interval: Duration, cancel: CancellationToken) {
        let mut states: HashMap<String, ScanState> = HashMap::new();
        loop {
            self.refresh_registry().await;
            let site = self.site.load_full();
            states.retain(|code, _| site.get(code).is_some());
            for q in &site.quizzes {
                let code = &q.info.code;
                let state = states.entry(code.clone()).or_default();
                let dir = self.quiz_dir(code);
                match scan(&dir) {
                    Ok(snap) if state.published.as_ref() == Some(&snap) => state.pending = None,
                    // let half-copied uploads finish first, unless nothing is published yet
                    Ok(snap)
                        if state.pending.as_ref() == Some(&snap)
                            || (state.published.is_none() && q.manifest.tracks.is_empty()) =>
                    {
                        match self.publish(code, &snap).await {
                            Ok(()) => state.published = Some(snap),
                            Err(e) => {
                                tracing::error!(quiz = %code, error = %e, "publishing failed, will retry")
                            }
                        }
                        state.pending = None;
                    }
                    Ok(snap) => state.pending = Some(snap),
                    Err(e) => {
                        tracing::error!(quiz = %code, error = %e, dir = %dir.display(), "cannot read library")
                    }
                }
            }
            tokio::select! {
                () = cancel.cancelled() => return,
                () = tokio::time::sleep(interval) => {}
            }
        }
    }

    pub async fn publish_now(self: &Arc<Self>, code: &str) -> Result<(), LibraryError> {
        self.refresh_registry().await;
        let snap = scan(&self.quiz_dir(code))?;
        self.publish(code, &snap).await
    }

    async fn publish(self: &Arc<Self>, code: &str, snap: &Snapshot) -> Result<(), LibraryError> {
        let dir = self.quiz_dir(code);
        tokio::fs::create_dir_all(self.audio_dir()).await?;
        let mut problems = Vec::new();
        let mut items: Vec<(TrackName, CachedAnalysis)> = Vec::new();
        let mut jobs = tokio::task::JoinSet::new();
        let permits = Arc::new(tokio::sync::Semaphore::new(workers()));
        for file in snap.keys() {
            let name = match TrackName::parse(file) {
                Ok(n) => n,
                Err(e) => {
                    problems.push(FileProblem {
                        file: file.clone(),
                        reason: format!("неправильное название: {e}"),
                    });
                    continue;
                }
            };
            let this = Arc::clone(self);
            let permits = Arc::clone(&permits);
            let path = dir.join(file);
            let file = file.clone();
            jobs.spawn(async move {
                let _permit = permits.acquire_owned().await;
                let res = this.prepare(&path).await;
                (file, name, res)
            });
        }
        while let Some(joined) = jobs.join_next().await {
            let (file, name, res) =
                joined.map_err(|e| LibraryError::Io(std::io::Error::other(e)))?;
            match res {
                Ok(a) => items.push((name, a)),
                Err(PrepareError::Media(e)) => problems.push(FileProblem {
                    file,
                    reason: e.to_string(),
                }),
                Err(PrepareError::Other(e)) => return Err(e),
            }
        }
        problems.sort_by(|a, b| a.file.cmp(&b.file));
        items.sort_by(|(a, _), (b, _)| {
            a.number
                .cmp(&b.number)
                .then_with(|| a.display().cmp(&b.display()))
        });
        let mut seen = HashSet::new();
        items.retain(|(name, a)| {
            let fresh = seen.insert(a.audio_id.clone());
            if !fresh {
                problems.push(FileProblem {
                    file: name.display(),
                    reason: "дубликат: такой же звук уже есть в наборе".to_owned(),
                });
            }
            fresh
        });

        let loudness: Vec<Loudness> = items.iter().map(|(_, a)| a.loudness).collect();
        let gains = normalization_gains(&loudness);
        let tracks: Vec<Track> = items
            .into_iter()
            .zip(gains)
            .map(|((n, a), gain)| Track {
                id: a.audio_id,
                composer: n.composer,
                work: n.work,
                part: n.part,
                section: n.section,
                duration: (a.duration * 1000.0).round() / 1000.0,
                gain,
            })
            .collect();

        self.report_problems(code, &problems).await;
        if tracks.is_empty() {
            if !snap.is_empty() {
                tracing::warn!(
                    quiz = code,
                    "no valid excerpts found, keeping the previous set"
                );
            }
            return Ok(());
        }
        let manifest = Manifest::new(tracks);
        let site = self.site.load_full();
        let Some(old) = site.get(code).map(|q| Arc::clone(&q.manifest)) else {
            return Ok(());
        };
        if manifest.version == old.version {
            return Ok(());
        }
        std::fs::create_dir_all(self.state_dir(code))?;
        let json = serde_json::to_vec(&manifest)?;
        if old.version != "empty" {
            write_atomic(&self.previous_path(code), &serde_json::to_vec(&*old)?)?;
        }
        write_atomic(&self.manifest_path(code), &json)?;
        let now = unix_now();
        let for_db = manifest.clone();
        let quiz = code.to_owned();
        self.db
            .call(move |c| db::apply_set(c, &quiz, &for_db, now))
            .await?;
        tracing::info!(quiz = code, version = %manifest.version, tracks = manifest.tracks.len(), "published set");

        let manifest = Arc::new(manifest);
        // the registry may have changed while files were processed, so start from the latest site
        let latest = self.site.load_full();
        let next = Site {
            quizzes: latest
                .quizzes
                .iter()
                .map(|q| Quiz {
                    info: q.info.clone(),
                    manifest: if q.info.code == code {
                        Arc::clone(&manifest)
                    } else {
                        Arc::clone(&q.manifest)
                    },
                })
                .collect(),
        };
        let keep: HashSet<String> = next
            .quizzes
            .iter()
            .flat_map(|q| q.manifest.tracks.iter())
            .chain(old.tracks.iter())
            .map(|t| t.id.clone())
            .collect();
        self.site.store(Arc::new(next));
        if let Err(e) = collect_garbage(&self.audio_dir(), &keep) {
            tracing::warn!(error = %e, "audio cleanup failed");
        }
        Ok(())
    }

    async fn prepare(&self, path: &Path) -> Result<CachedAnalysis, PrepareError> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| PrepareError::Other(e.into()))?;
        let source_hash = hex::encode(Sha256::digest(&bytes));
        let hash = source_hash.clone();
        let cached = self
            .db
            .call(move |c| db::analysis_get(c, &hash))
            .await
            .map_err(|e| PrepareError::Other(e.into()))?;
        if let Some(a) = cached
            && self
                .audio_dir()
                .join(format!("{}.mp3", a.audio_id))
                .is_file()
        {
            return Ok(a);
        }

        let tmp = self
            .audio_dir()
            .join(format!(".{}.tmp.mp3", &source_hash[..16]));
        let result = self.strip_and_analyze(path, &tmp).await;
        let analysis = match result {
            Ok(a) => a,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(e);
            }
        };
        let hash = source_hash;
        let stored = analysis.clone();
        let now = unix_now();
        self.db
            .call(move |c| db::analysis_put(c, &hash, &stored, now))
            .await
            .map_err(|e| PrepareError::Other(e.into()))?;
        Ok(analysis)
    }

    async fn strip_and_analyze(
        &self,
        src: &Path,
        tmp: &Path,
    ) -> Result<CachedAnalysis, PrepareError> {
        self.tools.strip_tags(src, tmp).await?;
        let analysis = self.tools.analyze(tmp).await?;
        let stripped = tokio::fs::read(tmp)
            .await
            .map_err(|e| PrepareError::Other(e.into()))?;
        let audio_id = hex::encode(&Sha256::digest(&stripped)[..12]);
        let dst = self.audio_dir().join(format!("{audio_id}.mp3"));
        if dst.is_file() {
            tokio::fs::remove_file(tmp)
                .await
                .map_err(|e| PrepareError::Other(e.into()))?;
        } else {
            sync_file(tmp).map_err(|e| PrepareError::Other(e.into()))?;
            tokio::fs::rename(tmp, &dst)
                .await
                .map_err(|e| PrepareError::Other(e.into()))?;
        }
        Ok(CachedAnalysis {
            audio_id,
            duration: analysis.duration,
            loudness: analysis.loudness,
        })
    }

    async fn report_problems(&self, code: &str, problems: &[FileProblem]) {
        for p in problems {
            tracing::warn!(quiz = code, file = %p.file, reason = %p.reason, "excerpt not published");
        }
        let fingerprint = hex::encode(Sha256::digest(
            problems
                .iter()
                .map(|p| format!("{}\n{}\n", p.file, p.reason))
                .collect::<String>(),
        ));
        let key = db::qkey("problems_fingerprint", code);
        let lookup = key.clone();
        let known = self
            .db
            .call(move |c| db::meta_get(c, &lookup))
            .await
            .ok()
            .flatten();
        if known.as_deref() == Some(fingerprint.as_str()) {
            return;
        }
        if !problems.is_empty() {
            let title = self
                .site
                .load()
                .get(code)
                .map_or_else(|| code.to_owned(), |q| q.info.title.clone());
            self.notifier
                .send(crate::report::render_problems(&title, problems))
                .await;
        }
        if let Err(e) = self
            .db
            .call(move |c| db::meta_set(c, &key, &fingerprint))
            .await
        {
            tracing::warn!(error = %e, "cannot store problem fingerprint");
        }
    }

    async fn report_registry_error(&self, error: Option<&RegistryError>) {
        let text = error.map(ToString::to_string).unwrap_or_default();
        let shown = text.clone();
        let known = self
            .db
            .call(|c| db::meta_get(c, "registry_error"))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if known == text {
            return;
        }
        if !text.is_empty() {
            self.notifier
                .send(vec![format!(
                    "<b>MahiEar · список викторин не принят</b>\n{}\nРаботает прежний список.",
                    crate::report::escape(&shown)
                )])
                .await;
        }
        if let Err(e) = self
            .db
            .call(move |c| db::meta_set(c, "registry_error", &text))
            .await
        {
            tracing::warn!(error = %e, "cannot store registry state");
        }
    }
}

enum PrepareError {
    Media(MediaError),
    Other(LibraryError),
}

impl From<MediaError> for PrepareError {
    fn from(e: MediaError) -> Self {
        match e {
            MediaError::Spawn { .. } | MediaError::Timeout { .. } => {
                Self::Other(LibraryError::Io(std::io::Error::other(e.to_string())))
            }
            other => Self::Media(other),
        }
    }
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4))
}

fn scan(dir: &Path) -> Result<Snapshot, std::io::Error> {
    let mut snap = Snapshot::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(snap),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || !name.to_ascii_lowercase().ends_with(".mp3") {
            continue;
        }
        snap.insert(
            name,
            Entry {
                size: meta.len(),
                modified: meta.modified().ok(),
            },
        );
    }
    Ok(snap)
}

fn collect_garbage(audio_dir: &Path, keep: &HashSet<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(audio_dir)? {
        let path = entry?.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !stem.starts_with('.') && !keep.contains(stem) {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    sync_file(&tmp)?;
    std::fs::rename(&tmp, path)
}

fn sync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?
        .sync_all()
}

pub fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}
