(function () {
  if (window.__mahiear) return;
  var app = document.getElementById('app');
  var box = document.getElementById('unsupported');
  if (!box || (app && app.childNodes.length > 0 && !document.getElementById('about'))) return;
  box.removeAttribute('hidden');
  if (app) app.style.display = 'none';
})();
