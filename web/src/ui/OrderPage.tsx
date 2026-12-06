import { AtSign, MessageCircle, Send } from 'lucide-preact';
import { navigate } from '../state';
import { ICON, TopBar } from './common';
import { Footer } from './Footer';

export const CHANNEL_URL = 'https://t.me/mahiron_hq';
export const ORDER_EMAIL = 'Mahiron.HQ@protonmail.com';

export function OrderPage() {
  return (
    <div class="screen order-page">
      <TopBar title="Заказать подготовку" onBack={() => navigate({ name: 'home' })} />
      <article class="prose">
        <h1 class="prose-title">Подготовка к вашей музыкальной викторине</h1>
        <p>
          Сделаю такой же тренажёр, как этот, под список произведений вашей викторины: нарезка отрывков, названия, случайные
          прогоны с самопроверкой, плейлист, работа без интернета. Викторина появится на этом сайте под своим адресом.
        </p>

        <div class="price-card">
          <p class="price-main">
            <span class="price-value tabular">15 000 ₽</span>
            <span class="price-note">за одну викторину, до 150 отрывков</span>
          </p>
          <p class="price-extra">
            Срочно, быстрее трёх дней: <span class="tabular">17 500 ₽</span>
          </p>
        </div>

        <h2>Как это устроено</h2>
        <ul>
          <li>Срок: до трёх дней после того, как согласован список отрывков.</li>
          <li>Отрывки подбираю и нарезаю сам или беру ваши, если они уже есть.</li>
          <li>Правки после сдачи входят в стоимость.</li>
          <li>Оплата: половина до начала работы, остальное по готовности. Работаю как самозанятый, на каждую оплату выдаю чек.</li>
          <li>Викторина может быть открытой для всех или доступной только по ссылке.</li>
          <li>При заказе составляется письменный договор: в нём закрепляются список отрывков, срок, стоимость и порядок оплаты.</li>
        </ul>

        <h2>Что нужно от вас</h2>
        <p>Список произведений и фрагментов, которые будут на викторине, и дата викторины.</p>

        <h2>Как заказать</h2>
        <p>Напишите любым удобным способом:</p>
        <ul class="contact-list">
          <li>
            <a class="contact" href={CHANNEL_URL} target="_blank" rel="noopener noreferrer">
              <Send {...ICON} />
              <span class="contact-text">
                <span class="contact-label">Личные сообщения канала в Telegram</span>
                <span class="contact-hint">t.me/mahiron_hq</span>
              </span>
            </a>
          </li>
          <li>
            <a class="contact" href={CHANNEL_URL} target="_blank" rel="noopener noreferrer">
              <MessageCircle {...ICON} />
              <span class="contact-text">
                <span class="contact-label">Комментарий под последним постом канала</span>
                <span class="contact-hint">с хештегом #MahiEar</span>
              </span>
            </a>
          </li>
          <li>
            <a class="contact" href={`mailto:${ORDER_EMAIL}`}>
              <AtSign {...ICON} />
              <span class="contact-text">
                <span class="contact-label">Почта</span>
                <span class="contact-hint">{ORDER_EMAIL}</span>
              </span>
            </a>
          </li>
        </ul>

        <p class="muted small order-rights">
          Отрывки на сайте используются в учебных целях. Если вы правообладатель записи и возражаете против её размещения,
          напишите на {ORDER_EMAIL}, и отрывок будет удалён.
        </p>
      </article>
      <Footer />
    </div>
  );
}
