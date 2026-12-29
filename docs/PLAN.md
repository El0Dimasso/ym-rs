# ym-rs — план и журнал

Дизайн: `docs/superpowers/specs/2026-12-23-native-ui-design.md`.

## Статус на 2026-12-23

**План A «Фундамент UI + плеер» (этапы 1–2 дизайна) — выполнен.**
План: `docs/superpowers/plans/2026-12-23-ym-rs-ui-foundation-player.md` (12 задач; ветка `plan-a-ui-foundation`, в `master` не влита — коммит `5219e64` → `e15c506`, затем `06aa416`, `df84776`).

**План B «Данные и экраны» (этап 3 дизайна) — выполнен.**
План: `docs/superpowers/plans/2026-12-23-ym-rs-data-screens.md` (8 задач; коммиты `24aec47` → `19fe95a`).
Сделано: `api.rs` (модели `Album`, `Artist`, `ArtistPage`, `Shelf`, `Card`, `SearchResults` и
запросы `landing3`/`feed`/`search_all`/лайкнутые альбомы, исполнители, плейлисты/`album_with_tracks`/
`artist_page`), `net.rs` (команды/события под них), `store.rs` (`search_history.json`, до 10
запросов), `ui/widgets.rs` (хит-зоны карточек/полок/табов/сеток, `shelf_capacity`, `grid_cols`),
`ui/mod.rs` (состояние экранов, загрузка с фильтрами поколений, `open_album`/`open_artist`,
поиск с debounce 300 мс и Enter, история, `GridCard`/`ShelfArrow`/табы), `ui/views.rs`
(Главное с hero и полками landing+feed, Поиск, Коллекция 4 вкладки, Альбом, Исполнитель;
`fit_two_lines` для двухстрочных названий). Тесты: `cargo test --lib` — 66 passed,
`tests/` — 11 passed (api-модуль входит в lib). Замеры (release): Private Bytes 8,4 → 10,8 МБ
(Главное → Коллекция → вкладки → Поиск), Working Set 22,4 → 34,5 МБ (пик 35,3 МБ),
`first_paint` 41–145 мс. Офлайн-смоук 5 экранов — окно открывается, рисует заглушки/ошибки;
реальный прогон — полки, ввод поиска в EDIT, карточка альбома → ссылка на исполнителя,
вкладки Коллекции, воспроизведение из Альбома. Документация: README.md, шапка спеки.

**Этап 4 «Обложки» — выполнен** (запрос пользователя: «трек вместе с картинкой подгружался,
чтобы контраст можно было видеть»). Сделано: `src/image.rs` (URL размера CDN 50/100/200/300/400,
1 img-воркер WinHTTP → GDI+ → PNG, диск-кеш `%LOCALAPPDATA%\ym-rs\covers\<fnv1a64>_<size>.png`,
LRU в памяти ≤ 120 картинок / ≤ 12 МБ, офлайн-режим, повтор битых файлов), `ui/draw.rs`
(`GdipDrawImageRectI`, клип скруглённым путём, `convert_image_to_png`, `load_cover`), `ui/mod.rs`
(`UiEvent::Cover`, `App::cover`, `tx_img`; старые записи кеша лайков без `cover_uri` теперь
считаются отсутствующими и догружаются через `tracks_by_ids`), `ui/views.rs` (обложки в карточках
полок/сеток/поиска, мини-обложки плейлистов в сайдбаре, шапки альбома/исполнителя/плейлиста,
строки треков, плеер; плейсхолдер-нота — пока картинка грузится). Тесты: `cargo test --
--test-threads=1` → exit 0 (lib 75 passed, tests 21 passed). Проверка: release в
`target\plan-a-build`; реальный прогон — Главное (10 обложек), «Мне нравится» (обложки строк и
плеера при воспроизведении), Альбом, Исполнитель, Поиск, вкладки Коллекции (альбомы, плейлисты),
27 PNG в диске-кеше, заголовок PNG `89 50 4E 47`; офлайн-старт с пустым профилем — ок; память
с обложками: Private Bytes 12,4 → 15,9 МБ, Working Set 29,4 → 40,2 МБ (пик 41,3 МБ).
Документация: README.md, PLAN.md, спека.

**Этап 5 «UX-обвязка» (план C) — выполнен.** План:
`docs/superpowers/plans/2026-12-23-ym-rs-ux-shell.md` (задачи 1–7; ветка `plan-a-ui-foundation`).
Сделано: `src/sha256.rs` (SHA-256 + HMAC-SHA256, без крейтов), `api::lyrics_url`/`lyrics`
(`GET /tracks/{id}/lyrics?format=TEXT&timeStamp=…&sign=…`; без подписи API отвечает 400,
с десктопным клиентом 403, с Android-клиентом 200 — проверено), `store.rs` (`Settings`:
`close_to_tray`, `cache_limit_mb`, `ai_wave`; `settings.json`), `workers.rs`/`player.rs`
(`PrepareCmd::CleanCache` c `keep`, `Queue::insert_next`/`jump_to`), `listen.rs`
(`YearSummary`, `ListenLog::summarize`, `Mark`), `net.rs` (`NetCmd::LoadLyrics`,
`NetEvent::Lyrics`), `ui/draw.rs` (`draw_dib_to_png`), `ui/widgets.rs` (хит-зоны очереди,
настроек, итогов), `ui/mod.rs` (панель очереди, `Queue::jump_to`, `request_lyrics`,
настройки/кэш/трей/ИИ/итоги, открытка 960×540 в `Pictures\YandexMusic(Rust)`,
контекстное меню `show_context_menu`/`MenuTarget`, буфер обмена, `Shell_NotifyIconW`
(закрытие прячет в трей, повторный запуск/клик показывает, меню «Выход»), `RegisterHotKey`
медиа-клавиш, отладочные ключи `--search <запрос>`, `--queue`, env `YM_RS_MUTEX` для
второго профиля/тестов), `ui/views.rs` (очередь, настройки, текст песни, итоги года;
иконка «Текст» только при `lyrics_available`). Тесты: `cargo test -- --test-threads=1` →
exit 0 (lib 89, main 16, offline 3, snapshot_views 5, startup 2). Проверка release в
`target\plan-a-build`: офлайн-смоук `settings`, `year_review` (фикстура истории: 34 ч 17 мин,
384 прослушивания, 3 трека/исполнителя, лучший день, серия 3 дн., любимый час 18:00),
`lyrics`, `liked --queue` (панель очереди, 4 трека); реальный прогон: Главное с полками и
обложками, поиск `--search daft` (лучший результат Daft Punk, треки, альбомы); трей:
`WM_CLOSE` скрывает окно (процесс жив), повторный запуск показывает окно, при
`close_to_tray=false` закрытие завершает процесс; память: Private Bytes 8,7 → 10,9 МБ,
WS 28,2 → 30,2 МБ (пик 36,1 МБ). Документация: README.md, PLAN.md, спека.

**Этапы 6 «Память и финал» и 7 «Волна по настроению» (5.15) — выполнены.**
План: `docs/superpowers/plans/2026-12-23-ym-rs-vibe-and-final.md` (задачи 1–6; ветка
`plan-a-ui-foundation`). Сделано: `src/image.rs` — LRU обложек ≤ 96 записей / ≤ 4 МБ;
`src/wave_plan.rs` — каталог из 79 проверенных ротор-станций, `RulePlanner` (нормализация,
темы, синонимы, опечатки Левенштейна ≤ 1, 2–4 станции, `title` ≤ 40 символов, фолбэк
`user:onyourwave` + «Не понял вайб — включил Мою волну»), `plan_from_ai_json`,
`plan_with_ai` (OpenAI-совместимый `chat/completions` через `winhttp`, Bearer-ключ,
таймаут 20 с, только станции каталога); `store.rs` — `vibe_seen.json` (до 400 id) и
`Snapshot.vibe` (промпт, название, станции, треки ≤ 500); `player.rs` — `Source::Vibe(String)`
(очередь ведёт себя как волна); `net.rs` — `NetCmd::AiWavePlan`/`NetEvent::AiWavePlan`;
`ui/mod.rs` — состояние волны по настроению, панель с многострочным EDIT (Enter — создать,
Shift+Enter — перенос, Esc — закрыть), чипсы-примеры, переключатель «ИИ», маршрутизация
vibe-батчей по старшему биту gen, `start_vibe`/`vibe_extend`/`on_vibe_batch`, восстановление
из снимка, ключ `--vibe <промпт>`; `ui/views.rs` — экран «Волна: {название}» (кнопки
«Слушать», «Обновить волну», «Изменить запрос», «Моя волна»), панель «Волна по настроению»,
кнопки «По настроению…» на «Моей волне» и «Создать волну…» в hero на Главном.
Тесты: `cargo test -- --test-threads=1` → exit 0 (lib 103, main 16, offline 3,
snapshot_views 5, startup 2). Проверка release в `target\plan-a-build`: офлайн-смоук —
экран «Моя волна» с «По настроению…», панель, ввод «ночной драйв по трассе» + Enter →
план и статус «Волна: офлайн (YM_RS_OFFLINE)»; реальный прогон — «ночной драйв по трассе»
(станции «За рулём, В дороге», 5 треков, играет; также через `--vibe`), «грустно и
спокойно» (станции «Грустное, Мечтательное, Спокойное, Отдыхаю», 5 треков), ИИ-режим с
недоступным endpoint → «ИИ недоступен — собрано правилами» (станции «Работаю, Для
концентрации, Без слов, Эмбиент»), неизвестный промпт → фолбэк «Моя волна» + note;
реальный ИИ-провайдер не проверялся (нужен endpoint/ключ). Замеры: Private Bytes
12,1 → 12,8 МБ, WS 37,0 → 38,4 МБ (пик 39,2 МБ), `first_paint` 147–269 мс.
Документация: README.md, PLAN.md, спека.

**Улучшение алгоритма «Волны по настроению» (24.12.2026, просьба пользователя).**
Проверка ротор-API показала: `mood:*`-станции (`mood:energetic`, `mood:aggressive`,
`mood:sad`, `mood:calm`) сами по себе не меняют энергию (выдача зависит от вкуса
пользователя), а у станций есть настройка `settings2.moodEnergy` (`active`/`fun`/`calm`/
`sad`/`all`). Рабочий способ — rotor session API: `POST /rotor/session/new` с сидами
`["user:onyourwave", "settingMoodEnergy:<mood>"]` (и станциями плана) → 5 треков, далее
`POST /rotor/session/{radioSessionId}/tracks` с очередью `{trackId, albumId}` (80+ треков
без повторов проверено). В `wave_plan.rs` — `MOODS` (Бодрое/Весёлое/Спокойное/Грустное),
`MOOD_TOPICS` (ключевые слова → mood), `WavePlan.mood`, `session_seeds`;
`api.rs` — `parse_rotor_session`, `rotor_session_new`, `rotor_session_tracks`;
`net.rs` — `VibeSessionNew`/`VibeSessionTracks`/`NetEvent::VibeSession`;
`store.rs` — `VibeSnapshot.mood`; `ui/mod.rs` — `vibe_mood`/`vibe_session`/`vibe_queue`,
сессионные запросы в `submit_vibe_wave`, `remember_vibe_queue`, `on_vibe_batch`
(новый `radioSessionId`, `unknown_session` → новая сессия), подпись «настроение: …» в
подзаголовке волны. Тесты: `cargo test -- --test-threads=1` → exit 0 (lib 110, main 17,
offline 3, snapshot_views 5, startup 2). Смоук release: «агрессивная музыка» → «Бодрое,
станции: Агрессивное» (Behemoth, Mick Gordon, Linkin Park), «активная музыка» → «Бодрое,
Моя волна» (фонк/электроника), «спокойная музыка» и «грустный вечер» → спокойные/замедленные
треки, 5 треков в очереди, играет. Документация: README.md, PLAN.md, спека 5.15.

**Полировка UI: шрифт, скорость загрузки, надёжность и анимации (24.12.2026, просьба
пользователя) — выполнена.** План: `docs/superpowers/plans/2026-12-24-ym-rs-ui-polish.md`
(задачи 1–7), спека `docs/superpowers/specs/2026-12-24-ui-polish-design.md` (средний вариант).
Сделано: `src/ui/draw.rs` — кэш указателей GDI+, `Font` по (px, bold) и `StringFormat` по
флагам (thread-local, без пересоздания); `theme.rs` — `TEXT_DIM` `#AEAEB9`, `mix`;
шрифты +1…+2 px по всему UI (`views.rs`, `widgets.rs`), `TextRenderingHintClearTypeGridFit`;
BackBuffer переиспользуется между кадрами; `src/ui/anim.rs` — easing, `hover_amount`,
`view_slide_px`, `smooth_to`, `panel_dx`, `eq_bar`, `playback_position`; `ui/mod.rs` —
таймер аниматора 16 мс (`TIMER_ANIM`, только пока есть активная анимация), hover-fade
120 мс, слайд экранов 160 мс, плавная прокрутка, выезд панели очереди, плавный прогресс
плеера между опросами MCI, эквалайзер у играющего трека и в плеере, частичная перерисовка
плеера (`views::paint_player_only` + `BackBuffer::present_rect` по `ps.rcPaint`), логотип
16 px; `workers.rs`/`net.rs` — `PrepareTx`: `Play` и `Prefetch`/`CleanCache` в отдельных
потоках (`ymrs-play`, `ymrs-prepare`), предзагрузка до 4 треков стартует сразу, быстрый путь
для закэшированного трека; надёжность — panic-hook в `%APPDATA%\ym-rs\crash.log`,
`catch_unwind` в `wnd_proc`, `try_borrow_mut()` в оконных/дочерних процедурах, снят
`panic = "abort"`, чистка предупреждений; `paint_settings`/`paint_lyrics`/`paint_year_review`
под новые размеры шрифта. Тесты: `cargo test -- --test-threads=1` → exit 0 (lib 126, main 17,
offline 3, snapshot_views 5, startup 2). Проверка release в `target\plan-a-build`: офлайн-смоук
9 экранов (главная, поиск, коллекция, альбом, исполнитель, волна, настройки, итоги, текст)
со скриншотами; реальный прогон — Главное с полками и обложками, воспроизведение волны,
«следующий» дважды (предзагрузка — переход мгновенный); CPU: простой 0,22 % ядра (141 мс
за 8 с), движение мышью по окну 3,14 %, воспроизведение 1,3–4,5 %; Private Bytes 11,5–13,7 МБ,
Working Set 32,9 МБ, `first_paint` 104–277 мс. Документация: README.md, PLAN.md, спеки.

Сделано:

- `src/ui/` — нативное окно Win32 + GDI+ (тема, DPI, сайдбар, топбар с EDIT-поиском,
  панель плеера, хит-зоны, прокрутка, меню, фокус, отрисовка через офскрин-буфер).
- `src/store.rs` — `ui_snapshot.json` (экраны, прокрутка, последние треки ≤ 500, плейлисты,
  `liked_count`, окно `x,y,w,h,maximized`), кеш лайков, журнал волны, настройки, журнал старта.
- `src/player.rs` — очередь, shuffle, repeat (все/один/выкл), история, план предзагрузки.
- `src/net.rs`, `src/workers.rs` — пул сетевых воркеров, аудио-воркер (MCI), подготовка трека,
  офлайн-режим (`YM_RS_OFFLINE=1`).
- Экраны: Главное, Плейлист (шапка + строки треков), Мне нравится (кеш, офлайн), Моя волна
  (офлайн-статус, «Слушать»/«Обновить волну»); заглушки для Поиска, Коллекции, Настроек и др.
- Лайки (кеш + сеть), «Моя волна» (батчи ротора, `wave_seen.json`), офлайн-старт из снимка.
- Тесты: `cargo test --lib` (46), `tests/snapshot_views.rs` (5), `tests/offline.rs` (3),
  `tests/startup.rs` (2), `src/main.rs` (3). Запуск: `cargo test -- --test-threads=1`.
- Замеры (release, 23.12.2026): `first_paint` медиана ~107 мс (обычно 88–145 мс, редкие
  выбросы до ~170 мс на троттлящем CPU); Private Bytes 6,4–6,7 МБ (пик 7,2 МБ),
  Working Set 22–23,5 МБ; `ym_rs_gui.exe` ≈ 0,85 МБ, `ym_rs.exe` ≈ 0,9 МБ.
- Документация: README.md (новый UI, клавиши, файлы, отладочные ключи, память, тесты),
  шапка спеки — статус этапов 1–2.

## Дальше

1. Этапы 1–7 выполнены; осталось: реальный ИИ-режим волны проверить с настоящим
   endpoint/ключом (когда пользователь его даст), профили/аккаунты и пожелания по мелочам.
2. Этап 9: публикация на GitHub — **только по явной команде пользователя** (сейчас нельзя).

## Журнал

- 2026-12-23: план A завершён (задачи 1–12; коммиты `5219e64` → `e15c506`).
  Замеры и документация обновлены, release собран в `target\release`.
- 2026-12-23: по просьбе пользователя — заголовок окна «YandexMusic(Rust)», логотип в
  сайдбаре: чёрный скруглённый квадрат с красной вспышкой из `ym.ico` (векторный контур
  `icons::LOGO_BURST`, 55 точек; цвет `theme::LOGO_SUN`; белый фон для светлой темы
  заложен в `theme::LOGO_BG`). Коммит `df84776` (ветка `plan-a-ui-foundation`).
- 2026-12-23: **счётчик времени прослушивания** (запрос пользователя; у Яндекса статистику
  не запросить, нужна своя для «Итогов года» с 15 декабря): `src/listen.rs` (v1
  `listening_history.json`: `total_ms`, треки/исполнители/дни/часы, `first`/`last`,
  `plays` при ≥ 30 с или ≥ половины длительности, финализация прошлых лет до итога + топ-50),
  интеграция в плеер (`ui/mod.rs`: `listen_tick` на 250-мс таймере, `listen_finalize` при
  смене трека/стопе/ошибке/выходе, сохранение с debounce 2 с) и `store::listen_history_file`.
  Тесты: `cargo test --lib` → 46 passed. Проверка в изолированном профиле (`play_smoke.ps1
  -Tag listen1 -WaitMs 34000`): в истории 35 181 мс, `plays: 1`, день и час записаны.
  Ветка `plan-a-ui-foundation` (в `master` пока не влита).
- 2026-12-23: **план B «Данные и экраны» завершён** (задачи 1–8; коммиты `24aec47` → `19fe95a`):
  `api.rs`/`net.rs`/`store.rs` (полки, поиск с историей, коллекция, альбом, исполнитель),
  `ui/mod.rs` (состояние и загрузка экранов, поиск с debounce/Enter, навигация), `ui/views.rs`
  (Главное, Поиск, Коллекция, Альбом, Исполнитель). По ходу: исправлена реентерабельная
  ошибка `RefCell already borrowed` в обработчике `EN_CHANGE` (программный `SetWindowTextW`
  синхронно шлёт `EN_CHANGE`), добавлен `fit_two_lines` (обрезка двухстрочных названий).
  Проверка: `cargo test -- --test-threads=1` exit 0 (lib 66, tests 11); офлайн-смоук 5 экранов;
  реальный прогон (полки, ввод поиска, вкладки, альбом→исполнитель, воспроизведение);
  Private Bytes 8,4–10,8 МБ, WS до 34,5 МБ (пик 35,3 МБ). README/PLAN/спека обновлены.
- 2026-12-23: **этап 4 «Обложки» завершён**: `src/image.rs`, правки `ui/draw.rs` (GDI+
  `GdipDrawImageRectI`, clip path, PNG-конвертация), `ui/mod.rs` (`UiEvent::Cover`, `App::cover`,
  догрузка старых лайков без `cover_uri`), `ui/views.rs` (обложки везде + плейсхолдер-нота);
  тесты: lib 75 + tests 21 passed; реальный/офлайн смоук, 27 PNG в диске-кеше; Private Bytes
  12,4–15,9 МБ, WS 29,4–40,2 МБ (пик 41,3 МБ). README/PLAN/спека обновлены.
- 2026-12-23: **этап 5 «UX-обвязка» завершён** (план C, задачи 1–7): `src/sha256.rs`
  (SHA-256/HMAC), `api::lyrics_url`/`lyrics`, `store::Settings`, `PrepareCmd::CleanCache`,
  `Queue::insert_next`/`jump_to`, `listen::YearSummary`, `NetCmd::LoadLyrics`, `ui/draw.rs`
  (`draw_dib_to_png`), `ui/widgets.rs` (новые хит-зоны), `ui/mod.rs` (очередь, настройки,
  трей, медиа-клавиши, контекстное меню, буфер обмена, текст песни, итоги года, открытка,
  `--search`, `--queue`, `YM_RS_MUTEX`), `ui/views.rs` (очередь, настройки, текст, итоги).
  По ходу: `WM_APP_SHOW_WINDOW` теперь вызывает `show_main_window` (повторный запуск
  показывает скрытое в трее окно); интеграционные тесты задают свой `YM_RS_MUTEX`, чтобы
  не конфликтовать с запущенным пользователем экземпляром. Проверка: `cargo test --
  --test-threads=1` exit 0 (lib 89, main 16, offline 3, snapshot_views 5, startup 2);
  офлайн-смоук settings/year_review/lyrics/liked+queue, реальный прогон Главное и поиск,
  трей-сценарий; Private Bytes 8,7–10,9 МБ, WS 28–30 МБ (пик 36,1 МБ). README/PLAN/спека
  обновлены.
- 2026-12-24: **этапы 6 и 7 завершены** (план `2026-12-23-ym-rs-vibe-and-final.md`, задачи
  1–6): LRU обложек ≤ 96 / ≤ 4 МБ; `src/wave_plan.rs` (79 станций, правила + ИИ через
  `chat/completions`), `vibe_seen.json`, `Snapshot.vibe`, `Source::Vibe`,
  `NetCmd::AiWavePlan`, панель «Волна по настроению» (EDIT, чипсы, ИИ-переключатель),
  экран «Волна: {название}», кнопки на «Моей волне» и Главном, ключ `--vibe`. Тесты:
  exit 0 (lib 103, main 16, offline 3, snapshot_views 5, startup 2). Смоук: офлайн-панель
  и ввод, реальные «ночной драйв по трассе» и «грустно и спокойно», фолбэк ИИ и фолбэк
  «Моя волна»; Private Bytes 12,1 → 12,8 МБ, WS 37–38,4 МБ (пик 39,2 МБ), first_paint
  147–269 мс. README/PLAN/спека обновлены.
- 2026-12-24: **поля ИИ-волны в «Настройках»** (просьба пользователя: не заставлять лезть
  в `settings.json` руками): в карточке «ИИ-волна» три нативных поля — «Адрес API», «Модель»,
  «API-ключ» (ключ с `ES_PASSWORD`, точки), `apply_ai_field`, `settings_tick`/`settings_flush`
  (debounce 400 мс + сохранение при уходе с экрана/закрытии), `sync_settings_edits`
  (показ/скрытие и позиция полей по `widgets::settings_layout`, прокрутка экрана настроек
  при низком окне), `settings_edit_proc` (Enter — следующее поле, Esc — в окно).
  Тесты: `cargo test -- --test-threads=1` → exit 0 (lib 105, main 16, offline 3,
  snapshot_views 5, startup 2). Смоук `--view settings`: ввод в три поля → `settings.json`
  (`endpoint`, `model`, `api_key`), перезапуск — поля заполнены из файла. README/PLAN/спека
  обновлены.
- 2026-12-24: **улучшен алгоритм «Волны по настроению»** (просьба пользователя): mood-пресеты
  `MOODS` (Бодрое/Весёлое/Спокойное/Грустное) → сид `settingMoodEnergy:<mood>` в rotor session
  API (`POST /rotor/session/new` → `POST /rotor/session/{radioSessionId}/tracks` с очередью
  выданных треков); `WavePlan.mood`, `session_seeds`, `api::rotor_session_new/tracks`,
  `NetCmd::VibeSessionNew/Tracks`, `NetEvent::VibeSession`, `VibeSnapshot.mood`,
  `vibe_session`/`vibe_queue` в UI, подпись «настроение: …». Тесты: exit 0 (lib 110, main 17,
  offline 3, snapshot_views 5, startup 2). Смоук: «агрессивная музыка» → Behemoth, Mick
  Gordon, Linkin Park; «активная музыка» → фонк/электроника; «спокойная музыка», «грустный
  вечер» → спокойные/замедленные треки; везде 5 треков, играет. README/PLAN/спека обновлены.
- 2026-12-24: **полировка UI завершена** (план `2026-12-24-ym-rs-ui-polish.md`, задачи 1–7;
  коммиты `5b82812`, `adb1532`, `44c4a6a`, `c4adbe7`, `e63b17b`, `d8c6865` → финальный):
  кэш GDI+/шрифтов/BackBuffer, ClearType и шрифты +1…+2 px, `TEXT_DIM` `#AEAEB9`, анимации
  (hover-fade, слайд экранов, выезд очереди, плавная прокрутка, плавный прогресс, эквалайзер,
  частичная перерисовка плеера), `PrepareTx` (отдельные потоки play/prepare, предзагрузка
  4 треков сразу), panic-hook в `crash.log`, `catch_unwind`/`try_borrow_mut`. Тесты: exit 0
  (lib 126, main 17, offline 3, snapshot_views 5, startup 2). Смоук: 9 офлайн-экранов со
  скриншотами, реальный прогон (Главное, волна, «следующий» ×2 без ожидания); CPU: простой
  0,22 %, hover 3,14 %, игра 1,3–4,5 % ядра (было ~20 %); Private Bytes 11,5–13,7 МБ,
  WS 32,9 МБ, `first_paint` 104–277 мс. README/PLAN/спеки обновлены.
- 2026-12-24: **замечания пользователя по UI + отзывчивость** (план
  `2026-12-24-ym-rs-ui-feedback.md`): эквалайзер анимируется (фаза от `now_ms % 60_000`),
  шапка «Моя волна» с отступами, поля «Настроек» не исчезают при прокрутке
  (`scroll_px` + `SetWindowRgn`), панель «Подобрать станции с помощью ИИ» —
  раскрывающийся блок с экспериментальным заголовком, многострочным полем (~66 px,
  перенос, Enter/Shift+Enter), вкладками «Топ / По жанру / Под настроение / Под занятие»,
  карточками-пресетами (3×2, листание строками), проверкой готовности ИИ; цвет полей —
  `colorref`. Профилирование `YM_RS_PERF`: полный кадр ускорен кэшем обложек-поверхностей
  (`draw::render_cover_surface`), брашем текста и буфером строк (47–126 → 17–34 мс),
  прокрутка — частичная перерисовка только контента (5–21 мс, 60–100 fps). Исправлено
  поле поиска: вертикальное центрирование и курсор, не прыгающий в начало после debounce.
  Тесты: `cargo test -- --test-threads=1` → exit 0 (lib 137, main 17, offline 3,
  snapshot_views 5, startup 2). Смоук: офлайн-волна (панель, вкладки, пресет, перенос
  текста), «Настройки» при прокрутке (поля видны, `SetWindowRgn`), реальный Главный
  (прокрутка 60–100 fps), поиск (курсор на месте). README/PLAN/спека обновлены.
- 2026-12-24: **Discord Rich Presence** (просьба пользователя: «сделай коннект с дискордом,
  чтобы все видели, что я слушаю, и где»; Application ID `1585733232526368790`):
  `src/discord_rpc.rs` — свой минимальный клиент Discord IPC (named pipe `discord-ipc-0…9`,
  handshake → READY → `SET_ACTIVITY`, поток `ymrs-discord`, переподключение, лог
  `YM_RS_DISCORD_LOG=1` → `discord.log`); `Settings::discord_rpc` (по умолчанию `true`),
  кнопка «Discord: вкл/выкл» в карточке «Окно и Discord» (`SettingsLayout::discord_toggle`,
  `Hit::SettingsDiscordToggle`), `App::sync_discord`/`playback_location` в таймере 250 мс:
  трек, исполнитель, источник (плейлист/альбом/исполнитель/поиск/лайки/волна), обложка,
  таймер с якорем (на паузе без таймера), кнопка на трек в Яндекс Музыке; активность
  только при реально звучащем/поставленном на паузу треке (`want_playing &&
  (audio_playing || paused)`), иначе очистка. Тесты: `cargo test -- --test-threads=1` →
  exit 0 (lib 145 passed, 1 ignored, main 17, offline 3, snapshot_views 5, startup 2);
  живой тест `discord_rpc::tests::live_discord_handshake_and_activity` с запущенным
  Discord прошёл (READY, SET_ACTIVITY с внешней обложкой принят, очистка null); смоук:
  офлайн-переключатель меняет `settings.json`, реальный запуск — `READY` и одна
  активность с корректной длительностью 208 с. Добавлена спека
  `docs/superpowers/specs/2026-12-24-discord-rich-presence.md`; README/PLAN обновлены.
- 2026-12-25: **Вход через Яндекс (OAuth device flow)** (просьба пользователя: «коннект с
  Яндекс аккаунтом… хочу с любого устройства»): src/oauth.rs (
equest_device_code,
  poll_token, разбор ответов и русские ошибки), src/ui/login.rs (LoginState,
  LoginPhase, поток spawn_login, отмена/поколения), iews::paint_login — экран входа
  в окне (код, https://ya.ru/device, таймер, «Открыть страницу», «Скопировать код»,
  ошибки, «Попробовать снова»); без токена ym_rs_gui.exe открывает окно входа вместо
  MessageBox; в «Настройках» кнопка «Сменить аккаунт»/«Войти через Яндекс»; ym_rs login
  без аргумента печатает код и опрашивает /token; после входа старый профиль выгружается
  из памяти, настройки и история прослушиваний сохраняются. Тесты: cargo test --
  --test-threads=1 → exit 0 (lib 152 passed, 2 ignored, main 21 passed, 1 ignored,
  offline 3, snapshot_views 5, startup 2). Смоук: офлайн без токена — экран входа,
  живой запрос кода (54MI6R34, таймер 04:56), копирование («Код скопирован ✓»), Esc →
  сброс ожидания, «Сменить аккаунт» → Esc → «Настройки», ym_rs login в консоли печатает
  код/ссылку и опрашивает /token. Спека:
  docs/superpowers/specs/2026-12-25-yandex-login.md; README/PLAN обновлены.
- 2026-12-25: **Исправлена «Волна: HTTP 400 — JSON parse error…»** (скриншот пользователя):
  `api::rotor_session_tracks` слал `queue` как объекты `{trackId, albumId}`, а сервер
  `/rotor/session/{id}/tracks` ждёт массив строк `{"queue":["trackId", …]}` (проверено
  живым запросом: объекты → 400 `Cannot deserialize value of type java.lang.String from
  Object value`, строки → 200). `vibe_queue`/`NetCmd::VibeSessionTracks` теперь `Vec<String>`,
  добавлены тесты `session_tracks_queue_is_string_array` и
  `error_message_reads_both_api_shapes`; `post_json`/`request` достают `result.message`
  из ошибок ротора, а не показывают сырой JSON. Тесты: lib 154, main 23 (+ ignored),
  offline 3, snapshot_views 5, startup 2 — зелёные.
- 2026-12-25: **Звуковой эквалайзер, Rubik Black, MFPlay-стриминг, винил и мини-плеер**
  (запросы m01738, m02327, m02503, m02665, m03341): src/audio_eq.rs — WASAPI loopback
  (ole32) → 3 сглаженные полосы, эквалайзер плеера и строки трека реагирует на реальный
  звук (fallback — синтетика), строка и плеер перерисовываются на 16-мс тике (прямой
  блит плеера); встроенный шрифт Rubik Black (ssets/fonts/, OFL 1.1) в GDI+ и EDIT;
  src/mfplay.rs — потоковое воспроизведение HTTPS через mfplay.dll с малым буфером
  (MCI/кэш — запасной путь), исправлен вызов IMFMediaPlayer::SetURL (REFGUID +
  PROPVARIANT длительности); винил по клику на обложку (вращение 15°/с, тонарм ведёт от
  края к центру пропорционально прогрессу); мини-плеер ym_rs_mini (конверт + пластинка
  наполовину в конверте, кнопки, перетаскивание, двойной клик). Спека:
  docs/superpowers/specs/2026-12-25-audio-reactive-vinyl-mini.md; README обновлён.
  Тесты: lib 163 (+2 ignored), main 23 (+1 ignored), offline 3, snapshot_views 5,
  startup 2 — зелёные; release собран и разложен в target\release.

- 2026-12-25: **Перемотка тонармом и односторонний визуализатор** (запросы m03736,
  m04003): в paint_vinyl_overlay под тонармом появилась шкала длины трека от внешней
  дорожки до края центральной обложки, заливка акцентом до позиции, время
  «текущее / всего» и игла остриём на шкале (iews::vinyl_stylus_line,
  VINYL_STYLUS_START/END, iews::vinyl_arm_span_px). Перетаскивание иглы
  (Hit::VinylArm, App::vinyl_drag) влево — вперёд, вправо — назад; на отпускании
  App::seek_to. Исправлен workers::stream_state: кратковременный STOPPED MFPlay
  при перемотке больше не считается концом трека (workers::stream_ended, тест
  stream_stopped_mid_track_is_not_treated_as_ended). Визуализатор стал односторонним:
  iews::paint_line_wave — столбики от нижнего края вверх; на виниле от низа окна до
  середины пластинки (потолок cy), в плеере — на фоне текста. В PLAN.md также
  записаны будущие идеи из m03859 (анимация смены пластинки, скины тонарма за часы).
  Спека: docs/superpowers/specs/2026-12-25-vinyl-tonearm-seek.md; README обновлён.
  Тесты: lib 166 (+2 ignored), main 23 (+1 ignored), offline 3, snapshot_views 5,
  startup 2 — зелёные; живой смоук перемотки 1:35 ↔ 0:52 без смены трека; release
  собран и разложен в target\release.

- 2026-12-25: **Плавный визуализатор 60 fps и заблаговременная догрузка волны**
  (запросы m04230, m04624): `audio_eq::spectrum` (32 полосы) + `peak()`;
  `views::paint_line_wave` строит столбики по реальному спектру каждый кадр (без
  `now`, прозрачность 58 в игре / 26 на паузе); на виниле диск и вращающаяся
  этикетка рендерятся в память (`VinylDiscSurface`, `VinylLabel`, `rotate_label`,
  premultiplied ARGB) и блитятся GDI (`blit_argb`/`StretchDIBits`), фоновик —
  `fill_gdi`; в плеере `fill_rects`. Для «Моей волны» и волны по настроению:
  `WaveMode::Extend`, `WAVE_AHEAD_MIN=3`, `WAVE_EXTEND_TARGET=4`,
  `WAVE_EXTEND_MAX_TRIES=5`, `count_preloaded_ahead`, `maybe_extend_wave`,
  `extend_active_wave`, очистка `prefetch_inflight` от устаревших/закешированных
  id; догрузка запускается заранее при ≤3 предзагруженных впереди и копит до 4
  свежих треков по батчам, чтобы на стыке порций не было паузы. Тихий
  `#[ignore]`-тест loopback (громкость ~2% на время теста). Спека:
  docs/superpowers/specs/2026-12-25-visualizer-60fps-wave-topup.md; README
  обновлён. Тесты: lib 167 (+3 ignored), main 23 (+1 ignored), offline 3,
  snapshot_views 5, startup 2 — зелёные; живой смоук: очередь волны 5 → 9 треков
  после клика «Следующий» без паузы.

- 2026-12-25: **Резкий всечастотный визуализатор и плейлист → волна** (запросы
  m04918, m04884). `audio_eq.rs`: FFT 2048 (`fft_in_place`), 24 логарифмические
  полосы 30 Гц–17 кГц с наклоном +3.5 дБ/октаву и шкалой −54…−10 дБ, раздельные
  сглаживания полос (12/85 мс) и спектра (4/40 мс), пересчёт раз в 8 мс, кольцевой
  буфер loopback; тесты `spectrum_hears_bass_mids_and_highs`. `views::paint_line_wave`:
  огибающая `0.62 + 0.38·sin(πt)^0.35`, высота `level^0.62`. В `ui/mod.rs`
  `PlaylistRadio` обобщён до `RadioContinuation`: при `Repeat::Off` на последнем
  треке любого конечного источника (плейлист, альбом, исполнитель, поиск, лайки,
  лента) создаётся rotor-сессия с затравкой `track:{id}`, батчи дописывают треки в
  очередь/строки, ретраи 3/2, `RADIO_GEN_BIT`; тест
  `radio_continuation_covers_every_finite_source`. Временные `examples/` удалены.
  Спека: docs/superpowers/specs/2026-12-25-visualizer-reactivity-playlist-radio.md.
  Тесты: lib 169 (+3 ignored), main 23 (+1 ignored), offline 3, snapshot_views 5,
  startup 2 — зелёные. Живой смоук: плейлист «Проба» (24) → клик по последнему
  треку → очередь и строки 29; после перемотки к концу сам заиграл следующий
  радио-трек, визуализатор в плеере реагирует и меняется. Release собран и
  разложен в target\release.

## Будущие идеи (записано по просьбе пользователя, m03859)

- **Анимация смены пластинки на виниле:** при переключении трека (или запуске нового
  трека, пока открыт винил) старая пластинка с обложкой убирается, и на её место
  въезжает/ставится пластинка следующего трека с новой обложкой. Нужно продумать
  направление/скорость и синхронизацию с тонармом (тонарм на время смены пластинки
  приподнимается/отводится в сторону).
- **Награды за прослушанные часы — скины на тонарм:** считать накопленное время
  прослушивания, открывать за часы стили тонарма (например, тонарм в стиле хохломы;
  со временем — новые стили, которые придумает пользователь). Выбор/применение скина
  в интерфейсе и хранение в settings.json.
