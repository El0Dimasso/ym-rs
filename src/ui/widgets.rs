//! Layout, hit zones and small helpers shared by the screens.

use super::theme::s;
use super::Rect;

/// «Мои миксы» shelf geometry (logical 96-DPI units): card width/step and
/// the maximum number of cards shown at once.
pub const MIX_CARD: i32 = 160;
pub const MIX_CARD_STEP: i32 = 174;
pub const MIX_VISIBLE: usize = 4;

#[derive(Clone, Debug)]
pub struct Layout {
    pub sidebar: Rect,
    pub topbar: Rect,
    pub content: Rect,
    pub player: Rect,
    pub back: Rect,
    pub fwd: Rect,
    pub search_edit: Rect,
    pub gear: Rect,
    pub player_cover: Rect,
    pub player_like: Rect,
    /// «Не нравится» — у самого правого края панели, противоположно сердцу.
    pub player_dislike: Rect,
    pub player_prev: Rect,
    pub player_play: Rect,
    pub player_next: Rect,
    pub player_shuffle: Rect,
    pub player_repeat: Rect,
    pub player_queue: Rect,
    pub player_lyrics: Rect,
    pub player_mini: Rect,
    pub player_seek: Rect,
    pub player_vol: Rect,
}

/// Ширина развёрнутой боковой панели, dp.
pub const SIDEBAR_W: i32 = 232;
/// Ширина свёрнутой боковой панели (колонка иконок и обложек), dp.
pub const SIDEBAR_W_COLLAPSED: i32 = 68;

/// Раскладка окна при произвольной ширине боковой панели (px, уже с DPI).
pub fn layout_with_sidebar(w: i32, h: i32, dpi: u32, sidebar_px: i32) -> Layout {
    let sb = sidebar_px.max(0);
    let tb = s(56, dpi);
    let pl = s(84, dpi);

    let sidebar = Rect::new(0, 0, sb, h);
    let topbar = Rect::new(sb, 0, (w - sb).max(0), tb);
    let player = Rect::new(0, (h - pl).max(0), w, pl);
    let content = Rect::new(sb, tb, (w - sb).max(0), (h - tb - pl).max(0));

    let btn = s(32, dpi);
    let btn_y = topbar.y + (tb - btn) / 2;

    let back = Rect::new(topbar.x + s(14, dpi), btn_y, btn, btn);
    let fwd = Rect::new(back.right() + s(6, dpi), btn_y, btn, btn);
    let gear = Rect::new(topbar.right() - s(12, dpi) - btn, btn_y, btn, btn);
    let se_x = fwd.right() + s(14, dpi);
    let se_w = (gear.x - s(10, dpi) - se_x).max(0);
    let search_edit = Rect::new(se_x, btn_y, se_w, btn);

    // Cover sits in the upper part of the bar so the seek row below never
    // overlaps the artwork or the time labels.
    let cy = player.y + s(35, dpi);
    let y32 = cy - btn / 2;
    let cover_sz = s(52, dpi);
    let player_cover = Rect::new(player.x + s(16, dpi), player.y + s(8, dpi), cover_sz, cover_sz);
    let player_like = Rect::new(player_cover.right() + s(234, dpi), y32, btn, btn);

    // Transport cluster, centred on the window.
    let play_sz = s(44, dpi);
    let gap = s(8, dpi);
    let total = btn * 4 + play_sz + gap * 4;
    let mut tx = player.x + w / 2 - total / 2;
    let player_shuffle = Rect::new(tx, y32, btn, btn);
    tx += btn + gap;
    let player_prev = Rect::new(tx, y32, btn, btn);
    tx += btn + gap;
    let player_play = Rect::new(tx, cy - play_sz / 2, play_sz, play_sz);
    tx += play_sz + gap;
    let player_next = Rect::new(tx, y32, btn, btn);
    tx += btn + gap;
    let player_repeat = Rect::new(tx, y32, btn, btn);

    // Right cluster: dislike at the far edge, then volume bar, volume icon,
    // queue, lyrics and mini. Dislike is opposite the heart so it cannot be
    // pressed by accident.
    let vol_w = s(80, dpi);
    let player_dislike = Rect::new(player.right() - s(16, dpi) - btn, y32, btn, btn);
    let vol_x = player_dislike.x - s(14, dpi) - vol_w;
    let player_vol = Rect::new(vol_x, cy - s(10, dpi), vol_w, s(20, dpi));
    let vol_icon_x = vol_x - s(6, dpi) - s(24, dpi);
    let player_queue = Rect::new(vol_icon_x - s(18, dpi) - btn, y32, btn, btn);
    let player_lyrics = Rect::new(player_queue.x - s(8, dpi) - btn, y32, btn, btn);
    let player_mini = Rect::new(player_lyrics.x - s(8, dpi) - btn, y32, btn, btn);

    let seek_h = s(18, dpi);
    let seek_y = player.bottom() - s(20, dpi);
    let seek_x = s(58, dpi);
    let seek_w = (w - s(116, dpi)).max(0);
    let player_seek = Rect::new(seek_x, seek_y, seek_w, seek_h);

    Layout {
        sidebar,
        topbar,
        content,
        player,
        back,
        fwd,
        search_edit,
        gear,
        player_cover,
        player_like,
        player_dislike,
        player_prev,
        player_play,
        player_next,
        player_shuffle,
        player_repeat,
        player_queue,
        player_lyrics,
        player_mini,
        player_seek,
        player_vol,
    }
}

/// Обычная раскладка с развёрнутой панелью — обёртка для тестов и мест без App.
pub fn layout(w: i32, h: i32, dpi: u32) -> Layout {
    layout_with_sidebar(w, h, dpi, s(SIDEBAR_W, dpi))
}

/// Кнопка сворачивания/разворачивания боковой панели.
pub fn sidebar_toggle_rect(sidebar: Rect, collapsed: bool, dpi: u32) -> Rect {
    if collapsed {
        Rect::new(sidebar.x + (sidebar.w - s(32, dpi)) / 2, sidebar.y + s(10, dpi), s(32, dpi), s(24, dpi))
    } else {
        Rect::new(sidebar.right() - s(24, dpi), sidebar.y + s(28, dpi), s(16, dpi), s(30, dpi))
    }
}

/// Minimum tracked client size so the chrome never collapses.
pub fn min_window_size(dpi: u32) -> (i32, i32) {
    (s(980, dpi), s(620, dpi))
}

/// Card geometry shared by shelves and grids (logical px at 96 DPI).
pub const CARD: i32 = 120;
pub const CARD_STEP: i32 = 136;
pub const CONTENT_PAD: i32 = 36;

/// Screen area below the top bar and above the player (x = sidebar, y = topbar bottom).
pub fn content_rect(w: i32, h: i32, dpi: u32) -> Rect {
    layout(w, h, dpi).content
}

/// How many 120px cards fit in one shelf row inside `content_w`.
pub fn shelf_capacity(content_w: i32, dpi: u32) -> usize {
    let pad = s(CONTENT_PAD, dpi);
    let step = s(CARD_STEP, dpi).max(1);
    (((content_w - 2 * pad + s(16, dpi)).max(0)) / step).max(1) as usize
}

/// Columns of a card grid (at least two so a grid never degenerates to one column).
pub fn grid_cols(content_w: i32, dpi: u32) -> usize {
    shelf_capacity(content_w, dpi).max(2)
}

/// Number of grid rows needed for `n` items.
pub fn grid_rows(n: usize, cols: usize) -> usize {
    (n + cols.max(1) - 1) / cols.max(1)
}

/// Label of the collapsible strip that expands the inline vibe panel.
pub const VIBE_TAB_LABEL: &str = "Подобрать станции с помощью ИИ";
/// Big accent headline above the inline vibe textarea.
pub const VIBE_HEADLINE: &str =
    "Экспериментальная функция: Попробуйте описать своё настроение, и ИИ подберёт волну под вас.";

/// Tabs of the preset-set browser on the «Волна по настроению» screen.
pub const VIBE_TABS: [&str; 4] = ["Топ", "По жанру", "Под настроение", "Под занятие"];

/// One preset AI set: a card that immediately submits `prompt` when clicked.
#[derive(Clone, Copy, Debug)]
pub struct VibePreset {
    pub title: &'static str,
    pub prompt: &'static str,
}

/// Preset cards per row in the preset browser.
pub const VIBE_CARD_COLS: usize = 3;

/// Ready-made sets per tab: «Топ», «По жанру», «Под настроение», «Под занятие».
pub const VIBE_PRESETS: [&[VibePreset]; 4] = [
    &[
        VibePreset { title: "Хиты и новинки", prompt: "самые популярные хиты и свежие новинки" },
        VibePreset { title: "Ночной драйв", prompt: "ночной драйв по трассе, энергичная электроника" },
        VibePreset { title: "Утренний старт", prompt: "бодрое утро, заряд энергии и позитива" },
        VibePreset { title: "Тихий вечер", prompt: "спокойный тихий вечер дома" },
        VibePreset { title: "Вечеринка", prompt: "вечеринка с друзьями, танцевальная музыка" },
        VibePreset { title: "Фон без слов", prompt: "фоновая музыка без слов для дел" },
        VibePreset { title: "Русский топ", prompt: "популярные русские песни и хиты" },
        VibePreset { title: "Зарубежный топ", prompt: "мировые хиты и популярные зарубежные песни" },
        VibePreset { title: "Хиты 2000-х", prompt: "золотые хиты нулевых, ностальгия" },
    ],
    &[
        VibePreset { title: "Рэп и хип-хоп", prompt: "рэп и хип-хоп" },
        VibePreset { title: "Рок", prompt: "рок-музыка: гитары, драйв" },
        VibePreset { title: "Электроника", prompt: "электронная музыка, техно и хаус" },
        VibePreset { title: "Джаз и блюз", prompt: "джаз и блюз, живой звук" },
        VibePreset { title: "Поп-музыка", prompt: "поп-музыка и любимые хиты" },
        VibePreset { title: "Инди", prompt: "инди-музыка и атмосферная альтернатива" },
        VibePreset { title: "Шансон", prompt: "шансон и душевные песни" },
        VibePreset { title: "Классика", prompt: "классическая музыка" },
        VibePreset { title: "Лоу-фай", prompt: "лоу-фай и чилл-бит музыка" },
    ],
    &[
        VibePreset { title: "Грустно и спокойно", prompt: "грустно и спокойно" },
        VibePreset { title: "Бодро и весело", prompt: "бодрое и весёлое настроение" },
        VibePreset { title: "Романтика", prompt: "романтичное, нежное настроение" },
        VibePreset { title: "Мечтательно", prompt: "мечтательное, атмосферное настроение" },
        VibePreset { title: "Мощно и агрессивно", prompt: "мощное и агрессивное настроение" },
        VibePreset { title: "Уютно", prompt: "уютное и тёплое настроение" },
        VibePreset { title: "Вдохновение", prompt: "вдохновляющее настроение для творчества" },
        VibePreset { title: "Спокойствие", prompt: "спокойствие и умиротворение" },
        VibePreset { title: "Драйв", prompt: "драйв и энергия" },
    ],
    &[
        VibePreset { title: "Тренировка", prompt: "энергичная музыка для тренировки" },
        VibePreset { title: "Учёба", prompt: "спокойная музыка для учёбы и концентрации" },
        VibePreset { title: "Дорога", prompt: "музыка в дорогу, драйв по трассе" },
        VibePreset { title: "Работа", prompt: "фоновая музыка для работы без слов" },
        VibePreset { title: "Уборка", prompt: "ритмичная музыка для уборки дома" },
        VibePreset { title: "Сон и отдых", prompt: "спокойная музыка для сна и отдыха" },
        VibePreset { title: "Готовка", prompt: "музыка для готовки и домашних дел" },
        VibePreset { title: "Прогулка", prompt: "музыка для прогулки по городу" },
        VibePreset { title: "Медитация", prompt: "спокойная музыка для медитации" },
    ],
];

/// Two-colour gradient pairs behind the preset cards.
pub const VIBE_PALETTES: [(u32, u32); 6] = [
    (0xFF5B4BC4, 0xFF2E2A6B),
    (0xFFC43B7A, 0xFF7A2350),
    (0xFF2C6BC9, 0xFF1E3F7A),
    (0xFFB0562C, 0xFF6E3520),
    (0xFF1F8A7A, 0xFF14524A),
    (0xFF6B4FA8, 0xFF3D2C63),
];

/// Geometry of the inline «Волна по настроению» strip, its expanded panel
/// and the preset browser, all inside the Wave `content` rect. `by` is the
/// top of the header buttons row (see `wave_tab_top` in `mod.rs`).
#[derive(Clone, Debug)]
pub struct VibeLayout {
    /// Collapsible strip under the header buttons (always painted).
    pub tab: Rect,
    /// Expanded panel below the strip (painted only when open).
    pub panel: Rect,
    pub headline: Rect,
    pub edit_frame: Rect,
    pub hint: Rect,
    pub submit: Rect,
    pub tabs: [Rect; VIBE_TABS.len()],
    /// Viewport for one row of preset cards.
    pub cards: Rect,
    pub arrow_up: Rect,
    pub arrow_down: Rect,
    /// Height of one preset row (scroll step of the arrows).
    pub row_h: i32,
    /// Y of the first track row when the panel is expanded.
    pub rows_top_open: i32,
    /// Y of the first track row right under the collapsed strip.
    pub rows_top_closed: i32,
    pub panel_h: i32,
}

/// Computes the inline vibe strip and panel geometry for the Wave screen.
pub fn vibe_layout(c: Rect, dpi: u32, by: i32) -> VibeLayout {
    let x0 = c.x + s(24, dpi);
    let w0 = (c.w - s(48, dpi)).max(0);
    let tab = Rect::new(x0, by + s(30, dpi) + s(16, dpi), s(440, dpi).min(w0), s(34, dpi));
    let py = tab.bottom() + s(8, dpi);
    let pad = s(14, dpi);
    let ix = x0 + pad;
    let iw = (w0 - pad * 2).max(0);
    let mut y = py + s(12, dpi);
    let headline = Rect::new(ix, y, iw, s(42, dpi));
    y = headline.bottom() + s(6, dpi);
    let edit_frame = Rect::new(ix, y, iw, s(66, dpi));
    y = edit_frame.bottom() + s(4, dpi);
    let hint = Rect::new(ix, y, iw, s(18, dpi));
    y = hint.bottom() + s(6, dpi);
    let row_h = s(30, dpi);
    let submit = Rect::new(ix + iw - s(176, dpi), y + (row_h - s(30, dpi)) / 2, s(176, dpi), s(30, dpi));
    let tabs = [
        Rect::new(ix, y, s(58, dpi), row_h),
        Rect::new(ix + s(64, dpi), y, s(92, dpi), row_h),
        Rect::new(ix + s(162, dpi), y, s(134, dpi), row_h),
        Rect::new(ix + s(302, dpi), y, s(118, dpi), row_h),
    ];
    y += row_h + s(8, dpi);
    let arrows_w = s(30, dpi);
    let cards = Rect::new(ix, y, (iw - arrows_w - s(8, dpi)).max(0), s(64, dpi));
    let arrow_up = Rect::new(ix + iw - arrows_w, cards.y, arrows_w, s(28, dpi));
    let arrow_down = Rect::new(ix + iw - arrows_w, cards.bottom() - s(28, dpi), arrows_w, s(28, dpi));
    let panel_h = cards.bottom() + s(12, dpi) - py;
    let panel = Rect::new(x0, py, w0, panel_h);
    VibeLayout {
        tab,
        panel,
        headline,
        edit_frame,
        hint,
        submit,
        tabs,
        cards,
        arrow_up,
        arrow_down,
        row_h: s(64, dpi) + s(8, dpi),
        rows_top_open: panel.bottom() + s(12, dpi),
        rows_top_closed: tab.bottom() + s(10, dpi),
        panel_h,
    }
}

/// Scrolling part of the Settings screen, below the fixed header.
pub fn settings_area(c: Rect, dpi: u32) -> Rect {
    let top = s(72, dpi).min(c.h);
    Rect::new(c.x, c.y + top, c.w, (c.h - top).max(0))
}

/// Top-right button on the Settings screen: sign in or switch account.
pub fn settings_account_button(c: Rect, dpi: u32) -> Rect {
    let w = s(200, dpi).min((c.w - s(48, dpi)).max(s(120, dpi)));
    Rect::new(c.right() - s(24, dpi) - w, c.y + s(18, dpi), w, s(34, dpi))
}

pub const VIZ_STYLES_COUNT: usize = 6;
pub const VIZ_CARD_H: i32 = 132;
pub const VIZ_HEADER_H: i32 = 26;
/// Сетка тонармов в настройках.
pub const TONEARMS_COLS: usize = 5;
pub const TONEARM_CELL_H: i32 = 184; // dp
pub const TONEARMS_GAP: i32 = 10; // dp
pub const TONEARMS_HEADER_H: i32 = 60; // title + hint
/// Высота карточки «Звук» (DIP): хватает на самую длинную вкладку «Эквалайзер».
pub const SOUND_CARD_H: i32 = 640;
pub const SOUND_TABS: [&str; 10] = [
    "Обзор",
    "Эквалайзер",
    "Тембр",
    "Бас",
    "Ясность",
    "Стерео",
    "Наушники",
    "Реверб",
    "Окружение",
    "Динамика",
];
/// Высота карточки «Перенос музыки» (DIP): заголовок, поле со ссылкой и место под итог.
pub const IMPORT_CARD_H: i32 = 236;
/// Group headings shown above the Settings cards, in layout order.
pub const SETTINGS_GROUP_HEADERS: [&str; 7] = [
    "ОФОРМЛЕНИЕ",
    "ЗВУК",
    "ОКНО И СИСТЕМА",
    "ХРАНИЛИЩЕ",
    "ИИ-ВОЛНА",
    "ПЕРЕНОС МУЗЫКИ",
    "СТАТИСТИКА",
];

/// Client x on a strength track → −100..+100 in steps of 5; center = 0.
pub fn viz_strength_from_track_x(tr: Rect, x: i32) -> i16 {
    let frac = ((x - tr.x) as f32 / tr.w.max(1) as f32).clamp(0.0, 1.0);
    let raw = frac * 200.0 - 100.0;
    (((raw / 5.0).round() as i16) * 5).clamp(-100, 100)
}

/// Client x on the visualizer-delay track → 0..=DELAY_MAX_MS in steps of DELAY_STEP_MS.
pub fn viz_delay_from_track_x(tr: Rect, x: i32) -> u16 {
    let frac = ((x - tr.x) as f32 / tr.w.max(1) as f32).clamp(0.0, 1.0);
    let step = crate::audio_eq::DELAY_STEP_MS as f32;
    let max = crate::audio_eq::DELAY_MAX_MS as f32;
    let v = ((frac * max) / step).round() * step;
    v.clamp(0.0, max) as u16
}

/// Positions of the Settings group headers, cards, mini-player slider,
/// visualizer controls and the three AI-wave input frames.
#[derive(Clone, Debug)]
pub struct SettingsLayout {
    pub headers: [Rect; 7],
    /// Карточка «Звук» под заголовком «ЗВУК».
    pub sound: Rect,
    pub mini: Rect,
    /// Кнопка «При сворачивании: вкл/выкл» в карточке мини-плеера.
    pub mini_toggle: Rect,
    /// Дорожка ползунка размера мини-плеера.
    pub mini_track: Rect,
    /// Three visualizer cards: mini, player, bar.
    pub viz: [Rect; 3],
    /// Style pills inside each visualizer card.
    pub viz_styles: [[Rect; VIZ_STYLES_COUNT]; 3],
    /// Strength slider tracks inside each visualizer card.
    pub viz_tracks: [Rect; 3],
    /// Delay card under the three visualizer cards.
    pub viz_delay: Rect,
    /// Delay slider track inside the delay card.
    pub viz_delay_track: Rect,
    /// Карточка «Снежок» (1 декабря — 28 февраля).
    pub snow: Rect,
    /// Кнопка «Снег: вкл / выкл» в карточке снега.
    pub snow_toggle: Rect,
    /// Карточка «Тонармы» (базовые + награды).
    pub tonearms: Rect,
    /// Прямоугольники карточек тонармов (по одному на `draw::TONEARM_SKINS`, тот же порядок).
    pub tonearm_cards: Vec<Rect>,
    pub tray: Rect,
    /// «В трей: вкл/выкл» button in the tray card.
    pub tray_toggle: Rect,
    /// «Discord: вкл/выкл» button in the tray card.
    pub discord_toggle: Rect,
    pub cache: Rect,
    pub ai: Rect,
    /// Карточка «Перенос музыки» под заголовком «ПЕРЕНОС МУЗЫКИ».
    pub import: Rect,
    /// Поле для ссылки на библиотеку/плейлист в карточке импорта.
    pub import_edit: Rect,
    /// Кнопка «Перенести» в карточке импорта.
    pub import_btn: Rect,
    /// Карточка «Обновления» под заголовком «СТАТИСТИКА».
    pub update: Rect,
    /// «Проверить обновления» в карточке обновлений.
    pub update_btn: Rect,
    /// «Авто: вкл/выкл» в карточке обновлений.
    pub update_toggle: Rect,
    pub year: Rect,
    pub about: Rect,
    pub ai_edits: [Rect; 3],
    pub total_h: i32,
}

/// Computes the Settings card rectangles for the given scroll offset.
pub fn settings_layout(c: Rect, dpi: u32, scroll: i32) -> SettingsLayout {
    let area = settings_area(c, dpi);
    let x = c.x + s(24, dpi);
    let w = (c.w - s(48, dpi)).max(0);
    let y0 = area.y + s(4, dpi);
    let mut y = y0 - scroll;
    let pad = s(16, dpi);
    let hh = s(VIZ_HEADER_H, dpi);
    let mut headers = [Rect::new(0, 0, 0, 0); 7];

    // 1. ОФОРМЛЕНИЕ: mini player size + three visualizer cards.
    headers[0] = Rect::new(x, y, w, hh);
    y += hh;
    let mini = Rect::new(x, y, w, s(132, dpi));
    let mini_toggle = Rect::new(
        mini.right() - pad - s(208, dpi),
        mini.y + s(6, dpi),
        s(208, dpi),
        s(30, dpi),
    );
    let mini_track = Rect::new(
        mini.x + pad,
        mini.y + s(86, dpi),
        (mini.w - 2 * pad - s(96, dpi)).max(0),
        s(32, dpi),
    );
    y = mini.bottom();
    let viz_gap = s(10, dpi);
    let vh = s(VIZ_CARD_H, dpi);
    let mut viz = [Rect::new(0, 0, 0, 0); 3];
    let mut viz_styles = [[Rect::new(0, 0, 0, 0); VIZ_STYLES_COUNT]; 3];
    let mut viz_tracks = [Rect::new(0, 0, 0, 0); 3];
    let ctrl_x = x + pad + s(52, dpi);
    let btn_h = s(30, dpi);
    let track_w = (w - 2 * pad - s(52, dpi) - s(64, dpi)).max(0);
    let pills_w = (w - 2 * pad - s(52, dpi)).max(0);
    let pill_gap = s(6, dpi);
    let pill_w = ((pills_w - pill_gap * (VIZ_STYLES_COUNT as i32 - 1))
        / VIZ_STYLES_COUNT as i32)
        .max(s(36, dpi));
    for p in 0..3 {
        y += viz_gap;
        viz[p] = Rect::new(x, y, w, vh);
        for i in 0..VIZ_STYLES_COUNT {
            viz_styles[p][i] = Rect::new(
                ctrl_x + i as i32 * (pill_w + pill_gap),
                y + s(54, dpi),
                pill_w,
                btn_h,
            );
        }
        viz_tracks[p] = Rect::new(ctrl_x, y + s(94, dpi), track_w, s(30, dpi));
        y = viz[p].bottom();
    }

    // Задержка визуализатора: карточка под тремя карточками визуализаторов.
    y += viz_gap;
    let viz_delay = Rect::new(x, y, w, s(96, dpi));
    let viz_delay_track = Rect::new(
        viz_delay.x + pad,
        viz_delay.y + s(52, dpi),
        (viz_delay.w - 2 * pad - s(72, dpi)).max(0),
        s(32, dpi),
    );
    y = viz_delay.bottom();

    // 1c. ОФОРМЛЕНИЕ: тонармы (базовые и награды) — сетка карточек.
    y += s(10, dpi);
    let n_skins = crate::ui::draw::TONEARM_SKINS.len();
    let cols = TONEARMS_COLS.max(1);
    let rows = (n_skins + cols - 1) / cols;
    let tgap = s(TONEARMS_GAP, dpi);
    let tgap_y = s(TONEARMS_GAP, dpi);
    let cell_w = ((w - 2 * pad - tgap * (cols as i32 - 1)) / cols as i32).max(0);
    let cell_h = s(TONEARM_CELL_H, dpi);
    let header_h = s(TONEARMS_HEADER_H, dpi);
    let tonearms_h = header_h
        + rows as i32 * cell_h
        + (rows as i32 - 1).max(0) * tgap_y
        + s(14, dpi);
    let tonearms = Rect::new(x, y, w, tonearms_h);
    let mut tonearm_cards = Vec::with_capacity(n_skins);
    for i in 0..n_skins {
        let col = (i % cols) as i32;
        let row = (i / cols) as i32;
        tonearm_cards.push(Rect::new(
            x + pad + col * (cell_w + tgap),
            tonearms.y + header_h + row * (cell_h + tgap_y),
            cell_w,
            cell_h,
        ));
    }
    y = tonearms.bottom();

    // 1d. ОФОРМЛЕНИЕ: снежок (1 декабря — 28 февраля).
    y += s(10, dpi);
    let snow = Rect::new(x, y, w, s(66, dpi));
    let snow_toggle = Rect::new(
        snow.right() - pad - s(120, dpi),
        snow.y + s(18, dpi),
        s(120, dpi),
        s(30, dpi),
    );
    y = snow.bottom();

    // 2. ЗВУК: собственная карточка с вкладками и ползунками.
    y += s(12, dpi);
    headers[1] = Rect::new(x, y, w, hh);
    y += hh;
    let sound = Rect::new(x, y, w, s(SOUND_CARD_H, dpi));
    y = sound.bottom();

    // 3. ОКНО И СИСТЕМА: tray + Discord toggles.
    y += s(12, dpi);
    headers[2] = Rect::new(x, y, w, hh);
    y += hh;
    let tray = Rect::new(x, y, w, s(66, dpi));
    let btn_w = s(120, dpi);
    let btn_gap = s(8, dpi);
    let btn_y = tray.y + s(18, dpi);
    let discord_toggle = Rect::new(tray.x + tray.w - pad - btn_w, btn_y, btn_w, s(30, dpi));
    let tray_toggle = Rect::new(discord_toggle.x - btn_gap - btn_w, btn_y, btn_w, s(30, dpi));
    y = tray.bottom();

    // 4. ХРАНИЛИЩЕ: cover cache limit.
    y += s(12, dpi);
    headers[3] = Rect::new(x, y, w, hh);
    y += hh;
    let cache = Rect::new(x, y, w, s(122, dpi));
    y = cache.bottom();

    // 5. ИИ-ВОЛНА: server endpoint, model and API key.
    y += s(12, dpi);
    headers[4] = Rect::new(x, y, w, hh);
    y += hh;
    let ai = Rect::new(x, y, w, s(196, dpi));
    let fx = x + s(16, dpi) + s(106, dpi);
    let fw = (x + w - s(16, dpi) - fx).max(s(80, dpi));
    let fy0 = ai.y + s(54, dpi);
    let step = s(36, dpi);
    let fh = s(28, dpi);
    let ai_edits = [
        Rect::new(fx, fy0, fw, fh),
        Rect::new(fx, fy0 + step, fw, fh),
        Rect::new(fx, fy0 + 2 * step, fw, fh),
    ];
    y = ai.bottom();

    // 6. ПЕРЕНОС МУЗЫКИ: ссылка на библиотеку другого аккаунта.
    y += s(12, dpi);
    headers[5] = Rect::new(x, y, w, hh);
    y += hh;
    let import = Rect::new(x, y, w, s(IMPORT_CARD_H, dpi));
    let imp_btn_w = s(170, dpi);
    let imp_row_y = import.y + s(58, dpi);
    let imp_row_h = s(30, dpi);
    let import_btn = Rect::new(import.x + import.w - pad - imp_btn_w, imp_row_y, imp_btn_w, imp_row_h);
    let imp_fx = import.x + pad;
    let imp_fw = (import_btn.x - s(8, dpi) - imp_fx).max(s(80, dpi));
    let import_edit = Rect::new(imp_fx, imp_row_y, imp_fw, imp_row_h);
    y = import.bottom();

    // 7. СТАТИСТИКА: update card + year review + about line.
    y += s(12, dpi);
    headers[6] = Rect::new(x, y, w, hh);
    y += hh;
    let update = Rect::new(x, y, w, s(66, dpi));
    let upd_btn_w = s(170, dpi);
    let upd_tog_w = s(112, dpi);
    let update_btn = Rect::new(
        update.x + update.w - pad - upd_btn_w,
        update.y + s(18, dpi),
        upd_btn_w,
        s(30, dpi),
    );
    let update_toggle = Rect::new(
        update_btn.x - s(8, dpi) - upd_tog_w,
        update.y + s(18, dpi),
        upd_tog_w,
        s(30, dpi),
    );
    y = update.bottom();
    y += s(8, dpi);
    let year = Rect::new(x, y, w, s(66, dpi));
    let about = Rect::new(x, year.bottom() + s(8, dpi), w, s(18, dpi));
    let total_h = (about.bottom() - y0) + s(10, dpi);
    SettingsLayout {
        headers,
        sound,
        mini,
        mini_toggle,
        mini_track,
        viz,
        viz_styles,
        viz_tracks,
        viz_delay,
        viz_delay_track,
        snow,
        snow_toggle,
        tonearms,
        tonearm_cards,
        tray,
        tray_toggle,
        discord_toggle,
        cache,
        ai,
        import,
        import_edit,
        import_btn,
        update,
        update_btn,
        update_toggle,
        year,
        about,
        ai_edits,
        total_h,
    }
}

/// Логический размер обложки мини-плеера (DIP при 96 dpi).
pub const MINI_SIZE_MIN: u16 = 150;
pub const MINI_SIZE_MAX: u16 = 420;
pub const MINI_SIZE_DEFAULT: u16 = 236;

/// Видимая доля диаметра диска в покое (задвинут под обложку) и при игре.
pub const MINI_VISIBLE_IN: f32 = 0.12;
pub const MINI_VISIBLE_OUT: f32 = 0.60;

/// Центр диска, при котором из-под обложки видно `visible` долю его диаметра
/// (visible = (disc_cx + r − sleeve.right()) / (2r)).
fn disc_cx_for_visible(sleeve_right: i32, r: i32, visible: f32) -> i32 {
    sleeve_right + (((2.0 * visible - 1.0) * r as f32).round() as i32)
}

/// Запас окна справа от края диска: тень диска (vinyl_shadow_pixels,
/// views.rs:486–510) выступает на s(4) + r + blur + 1.
fn mini_shadow_margin(dpi: u32, r: i32) -> i32 {
    let blur = ((r as f32 * 0.06).max(s(8, dpi) as f32)).ceil() as i32;
    s(4, dpi) + blur + s(2, dpi)
}

/// Переводит клиентский x ползунка в размер обложки мини-плеера (шаг 2 DIP).
pub fn mini_size_from_track_x(tr: Rect, x: i32) -> u16 {
    let frac = ((x - tr.x) as f32 / tr.w.max(1) as f32).clamp(0.0, 1.0);
    let px = MINI_SIZE_MIN as f32 + frac * (MINI_SIZE_MAX - MINI_SIZE_MIN) as f32;
    (((px / 2.0).round() as i32 * 2).clamp(MINI_SIZE_MIN as i32, MINI_SIZE_MAX as i32)) as u16
}

/// Clickable zones of the always-on-top mini player window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiniHit {
    PlayPause,
    Next,
    Like,
    Close,
}

/// Geometry of the compact vinyl mini player: an album sleeve with the
/// record pulled out to the right (~60 % visible while playing, ~12 % at
/// rest). The three playback buttons stay on the exposed part of the disc
/// (play/pause in the middle, next above, like below); the small close button
/// is on the sleeve corner.
#[derive(Clone, Copy, Debug)]
pub struct MiniLayout {
    pub w: i32,
    pub h: i32,
    pub sleeve: Rect,
    /// Disc centre in the pulled-out (playing) position.
    pub disc_cx: i32,
    /// Disc centre when tucked under the sleeve (rest position).
    pub disc_cx_in: i32,
    pub disc_cy: i32,
    pub disc_r: i32,
    pub play: Rect,
    pub next: Rect,
    pub like: Rect,
    pub close: Rect,
}

/// Раскладка мини-плеера для логической стороны обложки `sleeve_px`
/// (DIP при 96 dpi) и DPI окна. Все пропорции считаются от 236 px.
pub fn mini_layout(dpi: u32, sleeve_px: u16) -> MiniLayout {
    let sp = sleeve_px.clamp(MINI_SIZE_MIN, MINI_SIZE_MAX) as i32;
    let u = sp as f32 / 236.0;
    let pad = s((10.0 * u).round() as i32, dpi);
    let top = pad + s((4.0 * u).round() as i32, dpi);
    let sz = s(sp, dpi);
    let sleeve = Rect::new(pad, top, sz, sz);
    let r = s((108.0 * u).round() as i32, dpi);
    let disc_cy = top + sz / 2;
    let disc_cx_out = disc_cx_for_visible(sleeve.right(), r, MINI_VISIBLE_OUT);
    let disc_cx_in = disc_cx_for_visible(sleeve.right(), r, MINI_VISIBLE_IN);
    // Кнопки не ездят за диском: стоят на прежних местах (центр bx = sleeve.right() + r/2).
    let bx = sleeve.right() + (r as f32 * 0.50).round() as i32;
    let play_d = s((46.0 * u).round() as i32, dpi);
    let small_d = s((40.0 * u).round() as i32, dpi);
    let gap = s((50.0 * u).round() as i32, dpi);
    let play = Rect::new(bx - play_d / 2, disc_cy - play_d / 2, play_d, play_d);
    let next = Rect::new(bx - small_d / 2, disc_cy - gap - small_d / 2, small_d, small_d);
    let like = Rect::new(bx - small_d / 2, disc_cy + gap - small_d / 2, small_d, small_d);
    let close_sz = s((26.0 * u).round() as i32, dpi);
    let close_inset = s((8.0 * u).round() as i32, dpi);
    let close = Rect::new(sleeve.right() - close_sz - close_inset, sleeve.y + close_inset, close_sz, close_sz);
    let w = disc_cx_out + r + top.max(mini_shadow_margin(dpi, r));
    let disc_blur = ((r as f32 * 0.06).max(s(8, dpi) as f32)).ceil() as i32;
    let shadow_bottom = disc_cy + r + s(10, dpi) + disc_blur + 1;
    let h = ((top + sz).max(disc_cy + r) + top).max(shadow_bottom);
    MiniLayout {
        w,
        h,
        sleeve,
        disc_cx: disc_cx_out,
        disc_cx_in,
        disc_cy,
        disc_r: r,
        play,
        next,
        like,
        close,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    SidebarHome,
    SidebarSearch,
    SidebarCollection,
    SidebarWave,
    SidebarLiked,
    SidebarPlaylist(usize),
    SidebarMix(usize),
    SidebarRadio(usize),
    SidebarSpPlaylist(usize),
    ProfileSwitch(usize),
    SidebarSettings,
    SidebarToggle,
    SidebarZone,
    Back,
    Forward,
    SearchFocus,
    Gear,
    PlayPause,
    Prev,
    Next,
    Shuffle,
    Repeat,
    Like,
    Dislike,
    QueueBtn,
    LyricsBtn,
    MiniToggle,
    SeekBar,
    VolumeBar,
    TrackRow { index: usize },
    TrackCover { index: usize },
    /// Сердечко в строке трека: появляется при наведении (лайк как в Яндекс Музыке).
    TrackLike { index: usize },
    PlayerArtist(std::sync::Arc<str>),
    VinylOpen,
    VinylClose,
    VinylArm,
    /// Курсор в зоне тонарма (рука, противовес, стрелки): показывает стрелки скинов.
    VinylArmZone,
    /// Стрелка «предыдущий скин тонарма».
    VinylArmPrev,
    /// Стрелка «следующий скин тонарма».
    VinylArmNext,
    /// Оверлей вертушки: полоса у верхнего края, показывающая кнопку «Скины».
    VinylSkinsZone,
    /// Кнопка «Скины» в оверлее вертушки.
    VinylSkinsBtn,
    /// Каталог тонармов: клик по затемнению закрывает каталог.
    CatalogBackdrop,
    /// Тело панели каталога (глушит клики, не закрывает).
    CatalogPanel,
    /// Кнопка закрытия каталога (крестик).
    CatalogClose,
    /// Карточка тонарма в каталоге (индекс в `draw::TONEARM_SKINS`).
    CatalogCard(u8),
    HeroWave,
    HeroLiked,
    PlayAll,
    ShuffleAll,
    WaveRefresh,
    /// «Встряхнуть волну»: новое направление одним нажатием.
    WaveShake,
    // Plan B screens.
    Card { shelf: usize, item: usize },
    CardPlay { shelf: usize, item: usize },
    ShelfArrow { shelf: usize, dir: i32 },
    SearchTab(usize),
    SearchHistory(usize),
    SearchShowAll(usize),
    CollectionTab(usize),
    CollectionLiked,
    GridCard { section: usize, index: usize },
    HeroPlay(usize),
    AlbumPlay,
    AlbumShuffle,
    ArtistPlay,
    ArtistShuffle,
    ArtistLink(std::sync::Arc<str>),
    PagerArrow(i32),
    // Stage 5: queue panel, settings, lyrics, year review.
    QueuePanel,
    QueueClose,
    QueueRow { index: usize },
    SettingsClearCache,
    SettingsLimit(u32),
    SettingsTrayToggle,
    SettingsDiscordToggle,
    SettingsMiniAutoToggle,
    SettingsSnowToggle,
    SettingsAiToggle,
    /// Вкладка карточки «Звук» (0..9).
    SoundTab(u8),
    /// Тумблер параметра звука (id из sound_page).
    SoundToggle(u16),
    /// Ползунок параметра звука (id из sound_page).
    SoundSlider(u16),
    /// Пилюля-выбор: группа и индекс варианта.
    SoundChoice(u8, u8),
    /// Пресет звука (индекс в PRESETS).
    SoundPreset(u8),
    /// Сброс звука на плоский пресет.
    SoundReset,
    MiniSizeSlider,
    /// Visualizer style pill: place 0=mini, 1=player, 2=bar; style index in viz::VizPlace::styles().
    VizStyle { place: u8, style: u8 },
    /// Visualizer strength slider (value from client x, see viz_strength_from_track_x).
    VizStrength(u8),
    /// Visualizer delay slider (value from client x, see viz_delay_from_track_x).
    VizDelaySlider,
    /// Карточка тонарма-награды в настройках.
    TonearmCard(u8),
    SettingsYearReview,
    YearShare,
    SettingsLogin,
    /// Карточка «Обновления»: кнопка «Проверить обновления».
    UpdateCheck,
    /// Тумблер «Авто: вкл/выкл» в карточке обновлений.
    SettingsUpdateToggle,
    // Оверлей обновления.
    UpdateInstall,
    UpdateLater,
    UpdateSkip,
    UpdateOpenPage,
    UpdateRetry,
    UpdateRestart,
    UpdateNextLaunch,
    // Yandex sign-in overlay.
    LoginAction,
    LoginCancel,
    LoginOpenUrl,
    LoginCopy,
    // Stage 7: «Волна по настроению».
    WavePersonal,
    VibeCreate,
    VibeEdit,
    VibeToggle,
    VibeSubmit,
    VibeTab(usize),
    VibePreset(usize),
    VibeArrow(i32),
    VibeOpenSettings,
    // «Мои миксы» on the Home screen: sub-genre personal mixes.
    MixCard(usize),
    MixPlay(usize),
    MixArrow(i32),
    MixesRefresh,
    /// Строка сохранённого «Радио по треку» в секции «МОИ РАДИО» на странице волны.
    RadioRow(usize),
    // Spotify profile: sign-in, import and matched-library screens.
    SpClientField,
    SpLogin,
    SpImport,
    SpLikedPlay,
    SpLikedShuffle,
    SpPlaylistCard(usize),
    SpArtist(usize),
    SpRecentPlay(usize),
    SpViewPlay,
    SpViewShuffle,
    SpViewTrack(usize),
    /// Кнопка «Перенести» в карточке «Перенос музыки».
    ImportStart,
    /// Ползунок вертикальной полосы прокрутки контента.
    ScrollbarThumb,
}

/// Параметры вертикальной прокрутки, зафиксированные последним `clamp_scroll`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollInfo {
    /// Прямоугольник прокручиваемой области в координатах клиента.
    pub area: Rect,
    /// Полная высота контента, px.
    pub total: i32,
    /// Видимая высота (= area.h), px.
    pub view: i32,
}

/// Состояние перетаскивания ползунка прокрутки.
#[derive(Clone, Copy, Debug)]
pub struct ScrollbarDrag {
    /// На сколько px курсор ниже верхнего края ползунка в момент захвата.
    pub grab_dy: i32,
    pub track: Rect,
    pub thumb_h: i32,
    pub total: i32,
    pub view: i32,
}

/// Logical hover object: a parent widget together with its nested child hit
/// zones (track row + cover/artist link, card + play badge, hero + buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HoverGroup {
    TrackRow(usize),
    Card { shelf: usize, item: usize },
    HeroWave,
    HeroLiked,
    MixCard(usize),
}

impl Hit {
    /// Logical hover parent for this hit; `None` when the hit hovers alone.
    pub fn hover_group(&self) -> Option<HoverGroup> {
        match self {
            Hit::TrackRow { index } | Hit::TrackCover { index } | Hit::TrackLike { index } => {
                Some(HoverGroup::TrackRow(*index))
            }
            Hit::Card { shelf, item } | Hit::CardPlay { shelf, item } => {
                Some(HoverGroup::Card { shelf: *shelf, item: *item })
            }
            Hit::HeroWave | Hit::HeroPlay(0) => Some(HoverGroup::HeroWave),
            Hit::HeroLiked | Hit::HeroPlay(1) => Some(HoverGroup::HeroLiked),
            Hit::MixCard(index) | Hit::MixPlay(index) => Some(HoverGroup::MixCard(*index)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Hot {
    pub rect: Rect,
    pub hit: Hit,
    pub group: Option<HoverGroup>,
}

/// Hit zones collected while painting; the last added zone wins.
#[derive(Default)]
pub struct Hits(pub Vec<Hot>);

impl Hits {
    pub fn add(&mut self, r: Rect, h: Hit) {
        self.0.push(Hot { rect: r, hit: h, group: None });
    }
    /// Adds a zone that belongs to `group` for hover highlighting, while
    /// clicks and child hover states still use its own `hit`.
    pub fn add_grouped(&mut self, r: Rect, h: Hit, g: HoverGroup) {
        self.0.push(Hot { rect: r, hit: h, group: Some(g) });
    }
    /// Topmost hit under the cursor together with its hover group.
    pub fn hit_ex(&self, x: i32, y: i32) -> Option<(&Hit, Option<HoverGroup>)> {
        self.0.iter().rev().find(|h| h.rect.contains(x, y)).map(|h| (&h.hit, h.group))
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<&Hit> {
        self.hit_ex(x, y).map(|(h, _)| h)
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn retain(&mut self, mut f: impl FnMut(&Hit) -> bool) {
        self.0.retain(|h| f(&h.hit));
    }
    /// Drops every zone whose centre lies inside `r` (used when only the
    /// scrollable content area is repainted: sidebar, top bar and player hits
    /// stay valid while content hits are re-registered by the repaint).
    pub fn retain_outside(&mut self, r: Rect) {
        self.0.retain(|h| !r.contains(h.rect.x + h.rect.w / 2, h.rect.y + h.rect.h / 2));
    }
}

/// Hit zones painted by the player bar (so a partial player repaint can
/// keep every other screen's hit zones intact).
pub fn is_player_hit(h: &Hit) -> bool {
    matches!(
        h,
        Hit::PlayPause | Hit::Prev | Hit::Next | Hit::Shuffle | Hit::Repeat | Hit::Like
            | Hit::Dislike | Hit::QueueBtn | Hit::LyricsBtn | Hit::MiniToggle | Hit::SeekBar
            | Hit::VolumeBar | Hit::VinylOpen | Hit::PlayerArtist(_)
    )
}

/// Which part of the window a hover fade must repaint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverRegion {
    Content,
    Player,
    /// Sidebar and top bar chrome: repaint just those two rectangles.
    Chrome,
    Full,
}

/// Top bar hits (navigation arrows, search field, settings gear).
pub fn is_topbar_hit(h: &Hit) -> bool {
    matches!(h, Hit::Back | Hit::Forward | Hit::SearchFocus | Hit::Gear)
}

/// True для всех зон боковой панели (кнопка сворачивания и фон — тоже).
pub fn is_sidebar_hit(h: &Hit) -> bool {
    matches!(
        h,
        Hit::SidebarHome
            | Hit::SidebarSearch
            | Hit::SidebarCollection
            | Hit::SidebarWave
            | Hit::SidebarLiked
            | Hit::SidebarPlaylist(_)
            | Hit::SidebarMix(_)
            | Hit::SidebarRadio(_)
            | Hit::SidebarSpPlaylist(_)
            | Hit::ProfileSwitch(_)
            | Hit::SidebarSettings
            | Hit::SidebarToggle
            | Hit::SidebarZone
    )
}

pub fn hover_region(h: &Hit) -> HoverRegion {
    // Profile switch repaints the whole window (profile-bound data changes).
    if matches!(h, Hit::ProfileSwitch(_)) {
        return HoverRegion::Full;
    }
    if is_player_hit(h) {
        return HoverRegion::Player;
    }
    if is_sidebar_hit(h) || is_topbar_hit(h) {
        return HoverRegion::Chrome;
    }
    match h {
        Hit::VinylOpen | Hit::VinylClose | Hit::VinylArm | Hit::VinylArmZone
        | Hit::VinylArmPrev | Hit::VinylArmNext
        | Hit::VinylSkinsZone | Hit::VinylSkinsBtn
        | Hit::CatalogBackdrop | Hit::CatalogPanel | Hit::CatalogClose | Hit::CatalogCard(_)
        | Hit::LoginAction | Hit::LoginCancel | Hit::LoginOpenUrl | Hit::LoginCopy => HoverRegion::Full,
        Hit::SoundTab(_) | Hit::SoundToggle(_) | Hit::SoundSlider(_) | Hit::SoundChoice(_, _)
        | Hit::SoundPreset(_) | Hit::SoundReset => HoverRegion::Content,
        Hit::ScrollbarThumb => HoverRegion::Content,
        _ => HoverRegion::Content,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme;
    use crate::ui::Rect;

    #[test]
    fn layout_at_96dpi() {
        let l = layout(1180, 760, 96);
        assert_eq!(l.sidebar, Rect::new(0, 0, 232, 760));
        assert_eq!(l.topbar.x, 232);
        assert_eq!(l.topbar.h, 56);
        assert_eq!(l.player.y, 760 - 84);
        assert_eq!(l.player.w, 1180);
        assert_eq!(l.content, Rect::new(232, 56, 948, 620));
        let tb = l.topbar;
        let se = l.search_edit;
        assert!(se.x >= tb.x && se.y >= tb.y && se.right() <= tb.right() && se.bottom() <= tb.bottom());
        assert!(se.w > 200 && se.h >= 24, "search box must be usable: {se:?}");
        let p = l.player;
        let sk = l.player_seek;
        assert!(sk.x >= p.x && sk.y >= p.y && sk.right() <= p.right() && sk.bottom() <= p.bottom());
        assert!(sk.w > 200, "seek bar must span the player: {sk:?}");
        for b in [l.back, l.fwd, l.gear, l.player_like, l.player_dislike, l.player_prev, l.player_play, l.player_next, l.player_shuffle, l.player_repeat, l.player_queue, l.player_lyrics, l.player_mini, l.player_vol, l.player_cover] {
            assert!(b.w > 0 && b.h > 0, "zero-sized zone: {b:?}");
        }
    }

    #[test]
    fn player_dislike_is_opposite_like_and_does_not_overlap() {
        let l = layout(1400, 900, 96);
        assert_eq!(l.player_dislike.right(), l.player.right() - s(16, 96));
        assert!(l.player_dislike.x >= l.player_like.right() + s(400, 96));
        let cluster = [l.player_mini, l.player_lyrics, l.player_queue, l.player_vol, l.player_dislike];
        for (i, a) in cluster.iter().enumerate() {
            assert!(a.x >= l.player_repeat.right(), "cluster overlaps transport: {a:?}");
            for b in &cluster[i + 1..] {
                let overlap = a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom();
                assert!(!overlap, "cluster buttons overlap: {a:?} {b:?}");
            }
        }
        for dpi in [96u32, 120, 144] {
            let l = layout(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi);
            assert!(l.player_mini.x >= l.player_repeat.right(), "dpi {dpi}");
            assert!(l.player_vol.right() <= l.player_dislike.x, "dpi {dpi}");
            let btn = s(32, dpi);
            for b in [l.player_dislike, l.player_queue, l.player_lyrics, l.player_mini, l.player_like] {
                assert_eq!((b.w, b.h), (btn, btn), "dpi {dpi}: {b:?}");
            }
        }
        let min = layout(980, 620, 96);
        assert!(min.player_mini.x >= min.player_repeat.right(), "min window overlap");
    }

    #[test]
    fn player_seek_and_times_do_not_overlap_cover() {
        for dpi in [96u32, 120, 144, 168] {
            let l = layout(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi);
            let cov = l.player_cover;
            let sk = l.player_seek;
            let cur_time = Rect::new(l.player.x + s(14, dpi), sk.y, s(38, dpi), sk.h);
            let end_time = Rect::new(sk.right() + s(4, dpi), sk.y, s(44, dpi), sk.h);
            assert!(cov.bottom() <= cur_time.y, "cover overlaps time text at dpi {dpi}: {cov:?} {cur_time:?}");
            assert!(cov.bottom() <= sk.y, "cover overlaps seek row at dpi {dpi}: {cov:?} {sk:?}");
            assert!(cov.right() <= sk.x || cov.bottom() <= sk.y);
            assert!(cur_time.right() <= sk.x, "time label overlaps seek bar at dpi {dpi}");
            assert!(end_time.right() <= l.player.right() && end_time.y >= l.player.y);
            assert!(l.player_mini.right() <= l.player_lyrics.x && l.player_mini.w > 0);
            assert!(l.player_like.right() <= l.player_shuffle.x, "info overlaps transport at dpi {dpi}");
        }
    }

    #[test]
    fn layout_min_size_980x620_has_positive_content() {
        let l = layout(980, 620, 96);
        assert!(l.content.w > 0 && l.content.h > 0, "content: {:?}", l.content);
        assert_eq!(l.player.y, 620 - 84);
        assert_eq!(l.sidebar.h, 620);
        assert!(l.search_edit.w > 100);
        assert!(l.player_seek.w > 100);
        // Controls must not overlap each other on the transport row.
        let buttons = [l.player_shuffle, l.player_prev, l.player_play, l.player_next, l.player_repeat];
        for w in buttons.windows(2) {
            assert!(w[0].right() <= w[1].x, "overlap: {:?} {:?}", w[0], w[1]);
        }
        assert!(l.player_like.right() <= l.player_shuffle.x, "info overlaps transport");
        assert!(l.player_repeat.right() <= l.player_lyrics.x, "transport overlaps right cluster");
        assert!(l.player_lyrics.right() <= l.player_queue.x);
        assert!(l.player_queue.right() <= l.player_vol.x);
    }

    #[test]
    fn min_window_size_scales_with_dpi() {
        assert_eq!(min_window_size(96), (980, 620));
        assert_eq!(min_window_size(120), (1225, 775));
    }

    #[test]
    fn player_hits_are_recognised_and_can_be_stripped() {
        let mut hits = Hits::default();
        hits.add(Rect::new(0, 0, 10, 10), Hit::PlayPause);
        hits.add(Rect::new(0, 0, 10, 10), Hit::TrackRow { index: 3 });
        hits.add(Rect::new(0, 0, 10, 10), Hit::SeekBar);
        hits.add(Rect::new(0, 0, 10, 10), Hit::QueueRow { index: 0 });
        hits.add(Rect::new(0, 0, 10, 10), Hit::Like);
        hits.add(Rect::new(0, 0, 10, 10), Hit::Dislike);
        hits.retain(|h| !is_player_hit(h));
        let left: Vec<_> = hits.0.iter().map(|h| h.hit.clone()).collect();
        assert_eq!(left, vec![Hit::TrackRow { index: 3 }, Hit::QueueRow { index: 0 }]);
        assert!(is_player_hit(&Hit::VolumeBar));
        assert!(is_player_hit(&Hit::Dislike));
        assert!(!is_player_hit(&Hit::Gear));
        assert!(!is_player_hit(&Hit::QueueClose));
    }

    #[test]
    fn content_rect_does_not_overlap_player_or_topbar() {
        let c = content_rect(1180, 760, 96);
        assert_eq!(c, Rect::new(232, 56, 948, 760 - 56 - 84));
        assert!(c.bottom() <= 760 - 84, "content overlaps the player: {c:?}");
        assert!(c.x >= 232 && c.y >= 56, "content overlaps sidebar/topbar: {c:?}");
        let c2 = content_rect(1920, 1080, 120);
        assert_eq!(c2.x, 290); // 232 * 1.25
        assert!(c2.bottom() <= 1080 - 105);
    }

    #[test]
    fn shelf_capacity_and_grid_cols() {
        // Window 1180 wide → content 948 wide → 6 cards (948 - 72 + 16) / 136 = 6.
        let cw = content_rect(1180, 760, 96).w;
        assert_eq!(cw, 948);
        assert_eq!(shelf_capacity(cw, 96), 6);
        assert_eq!(grid_cols(cw, 96), 6);
        assert_eq!(shelf_capacity(1920 - 232, 96), 12);
        assert_eq!(shelf_capacity(100, 96), 1, "narrow shelf still shows one card");
        assert_eq!(grid_cols(100, 96), 2, "grid keeps at least two columns");
        assert_eq!(grid_rows(0, 6), 0);
        assert_eq!(grid_rows(1, 6), 1);
        assert_eq!(grid_rows(6, 6), 1);
        assert_eq!(grid_rows(7, 6), 2);
        assert_eq!(grid_rows(13, 6), 3);
    }

    #[test]
    fn mix_hits_share_card_hover_group_and_content_region() {
        assert_eq!(Hit::MixCard(2).hover_group(), Some(HoverGroup::MixCard(2)));
        assert_eq!(Hit::MixPlay(2).hover_group(), Some(HoverGroup::MixCard(2)));
        assert_eq!(hover_region(&Hit::MixCard(0)), HoverRegion::Content);
        assert_eq!(hover_region(&Hit::MixPlay(0)), HoverRegion::Content);
        assert_eq!(hover_region(&Hit::MixArrow(1)), HoverRegion::Content);
        assert_eq!(hover_region(&Hit::MixesRefresh), HoverRegion::Content);
    }

    #[test]
    fn hits_returns_topmost() {
        let mut h = Hits::default();
        h.add(Rect::new(0, 0, 100, 100), Hit::Back);
        h.add(Rect::new(50, 50, 100, 100), Hit::Forward);
        assert_eq!(h.hit(10, 10), Some(&Hit::Back));
        assert_eq!(h.hit(60, 60), Some(&Hit::Forward));
        assert_eq!(h.hit(200, 200), None);
        h.clear();
        assert_eq!(h.hit(60, 60), None);
    }

    #[test]
    fn hit_ex_resolves_grouped_rows_and_children() {
        let mut h = Hits::default();
        h.add_grouped(Rect::new(0, 0, 500, 40), Hit::TrackRow { index: 3 }, HoverGroup::TrackRow(3));
        h.add_grouped(Rect::new(10, 4, 30, 30), Hit::TrackCover { index: 3 }, HoverGroup::TrackRow(3));
        h.add_grouped(
            Rect::new(60, 20, 300, 16),
            Hit::ArtistLink("a".into()),
            HoverGroup::TrackRow(3),
        );
        h.add_grouped(Rect::new(0, 40, 500, 40), Hit::TrackRow { index: 4 }, HoverGroup::TrackRow(4));
        h.add_grouped(Rect::new(10, 44, 30, 30), Hit::TrackCover { index: 4 }, HoverGroup::TrackRow(4));

        let plain = |(hit, group): (&Hit, Option<HoverGroup>)| (hit.clone(), group);
        assert_eq!(
            h.hit_ex(200, 2).map(plain),
            Some((Hit::TrackRow { index: 3 }, Some(HoverGroup::TrackRow(3))))
        );
        assert_eq!(
            h.hit_ex(20, 10).map(plain),
            Some((Hit::TrackCover { index: 3 }, Some(HoverGroup::TrackRow(3))))
        );
        match h.hit_ex(100, 25).map(plain) {
            Some((Hit::ArtistLink(id), Some(HoverGroup::TrackRow(3)))) => assert_eq!(&*id, "a"),
            other => panic!("expected artist link inside row 3, got {other:?}"),
        }
        assert_eq!(
            h.hit_ex(400, 42).map(plain),
            Some((Hit::TrackRow { index: 4 }, Some(HoverGroup::TrackRow(4))))
        );
        assert_eq!(
            h.hit_ex(20, 50).map(plain),
            Some((Hit::TrackCover { index: 4 }, Some(HoverGroup::TrackRow(4))))
        );
        // `hit` keeps its old behaviour.
        assert_eq!(h.hit(20, 10), Some(&Hit::TrackCover { index: 3 }));
    }

    #[test]
    fn hover_target_normalizes_grouped_hits() {
        use crate::ui::HoverTarget;
        let row = |i| Hit::TrackRow { index: i };
        let cover = |i| Hit::TrackCover { index: i };

        let row3 = HoverTarget::new(&row(3), Some(HoverGroup::TrackRow(3)));
        assert_eq!(row3, HoverTarget::Group(HoverGroup::TrackRow(3)));
        assert_eq!(row3, HoverTarget::new(&cover(3), Some(HoverGroup::TrackRow(3))));
        // Even without an explicit group the hit's own parent mapping applies.
        assert_eq!(HoverTarget::new(&row(3), None), HoverTarget::new(&cover(3), None));
        assert_eq!(HoverTarget::new(&row(3), None), row3);
        assert_eq!(
            HoverTarget::new(&Hit::TrackLike { index: 3 }, None),
            HoverTarget::Group(HoverGroup::TrackRow(3))
        );

        let artist = |g| {
            HoverTarget::new(&Hit::ArtistLink("x".into()), Some(HoverGroup::TrackRow(g)))
        };
        assert_ne!(artist(3), artist(4));
        assert_eq!(artist(3), row3);

        let card = |h| HoverTarget::new(&h, Some(HoverGroup::Card { shelf: 1, item: 2 }));
        assert_eq!(
            card(Hit::Card { shelf: 1, item: 2 }),
            card(Hit::CardPlay { shelf: 1, item: 2 })
        );
        assert_eq!(
            HoverTarget::new(&Hit::Card { shelf: 1, item: 2 }, None),
            HoverTarget::new(&Hit::CardPlay { shelf: 1, item: 2 }, None)
        );

        assert_eq!(
            HoverTarget::new(&Hit::HeroWave, None),
            HoverTarget::new(&Hit::HeroPlay(0), None)
        );
        assert_eq!(
            HoverTarget::new(&Hit::HeroLiked, None),
            HoverTarget::new(&Hit::HeroPlay(1), None)
        );
        assert_ne!(
            HoverTarget::new(&Hit::HeroWave, None),
            HoverTarget::new(&Hit::HeroPlay(1), None)
        );

        let grid = Hit::GridCard { section: 0, index: 1 };
        assert_eq!(HoverTarget::new(&grid, None), HoverTarget::Hit(grid));
    }

    #[test]
    fn hover_region_routes_content_player_and_full() {
        let content = [
            Hit::TrackRow { index: 0 },
            Hit::TrackCover { index: 0 },
            Hit::TrackLike { index: 0 },
            Hit::ArtistLink("x".into()),
            Hit::Card { shelf: 0, item: 0 },
            Hit::CardPlay { shelf: 0, item: 0 },
            Hit::GridCard { section: 0, index: 0 },
            Hit::HeroWave,
            Hit::HeroPlay(0),
            Hit::HeroLiked,
            Hit::QueueRow { index: 0 },
            Hit::SettingsLimit(1024),
            Hit::VibeCreate,
            Hit::CollectionLiked,
            Hit::SettingsSnowToggle,
        ];
        for h in content {
            assert_eq!(hover_region(&h), HoverRegion::Content, "{h:?}");
        }
        let player = [
            Hit::PlayPause,
            Hit::Prev,
            Hit::Next,
            Hit::Shuffle,
            Hit::Repeat,
            Hit::Like,
            Hit::Dislike,
            Hit::SeekBar,
            Hit::VolumeBar,
            Hit::PlayerArtist("x".into()),
            Hit::MiniToggle,
        ];
        for h in player {
            assert_eq!(hover_region(&h), HoverRegion::Player, "{h:?}");
        }
        let chrome = [
            Hit::SidebarHome,
            Hit::SidebarSearch,
            Hit::SidebarCollection,
            Hit::SidebarWave,
            Hit::SidebarLiked,
            Hit::SidebarSettings,
            Hit::SidebarPlaylist(0),
            Hit::SidebarToggle,
            Hit::SidebarZone,
            Hit::Back,
            Hit::Forward,
            Hit::SearchFocus,
            Hit::Gear,
        ];
        for h in chrome {
            assert_eq!(hover_region(&h), HoverRegion::Chrome, "{h:?}");
        }
        let full = [
            Hit::VinylClose,
            Hit::VinylArm,
            Hit::VinylArmZone,
            Hit::VinylArmPrev,
            Hit::VinylArmNext,
            Hit::VinylSkinsZone,
            Hit::VinylSkinsBtn,
            Hit::CatalogBackdrop,
            Hit::CatalogPanel,
            Hit::CatalogClose,
            Hit::CatalogCard(0),
            Hit::LoginAction,
            Hit::LoginCancel,
            Hit::LoginOpenUrl,
            Hit::LoginCopy,
            Hit::ProfileSwitch(0),
            Hit::ProfileSwitch(1),
        ];
        for h in full {
            assert_eq!(hover_region(&h), HoverRegion::Full, "{h:?}");
        }
        // Spotify-specific hits: pinned playlist is sidebar chrome, cards and
        // buttons live in the content area; profile switch is handled above.
        assert!(is_sidebar_hit(&Hit::SidebarSpPlaylist(0)));
        assert!(is_sidebar_hit(&Hit::ProfileSwitch(0)));
        assert_eq!(hover_region(&Hit::SidebarSpPlaylist(0)), HoverRegion::Chrome);
        for h in [
            Hit::SpClientField,
            Hit::SpLogin,
            Hit::SpImport,
            Hit::SpLikedPlay,
            Hit::SpLikedShuffle,
            Hit::SpPlaylistCard(0),
            Hit::SpArtist(0),
            Hit::SpRecentPlay(0),
            Hit::SpViewPlay,
            Hit::SpViewShuffle,
            Hit::SpViewTrack(0),
        ] {
            assert_eq!(hover_region(&h), HoverRegion::Content, "{h:?}");
        }
    }

    #[test]
    fn layout_with_sidebar_and_toggle_rect() {
        let full = layout(1200, 800, 96);
        let same = layout_with_sidebar(1200, 800, 96, theme::s(SIDEBAR_W, 96));
        assert_eq!(same.sidebar, full.sidebar);
        assert_eq!(same.content, full.content);
        assert_eq!(same.topbar, full.topbar);
        let narrow = layout_with_sidebar(1200, 800, 96, theme::s(SIDEBAR_W_COLLAPSED, 96));
        assert_eq!(narrow.sidebar, Rect::new(0, 0, 68, 800));
        assert_eq!(narrow.content.x, 68);
        assert_eq!(narrow.content.w, 1200 - 68);
        assert_eq!(narrow.topbar.x, 68);
        assert_eq!(narrow.player, Rect::new(0, 800 - 84, 1200, 84));
        assert!(narrow.back.x >= 68 && narrow.search_edit.w > 0);
        for dpi in [96u32, 120] {
            for collapsed in [false, true] {
                let sb = if collapsed {
                    Rect::new(0, 0, theme::s(SIDEBAR_W_COLLAPSED, dpi), 800)
                } else {
                    Rect::new(0, 0, theme::s(SIDEBAR_W, dpi), 800)
                };
                let r = sidebar_toggle_rect(sb, collapsed, dpi);
                assert!(r.x >= sb.x && r.right() <= sb.right(), "toggle in sidebar collapsed={collapsed} dpi={dpi}: {r:?}");
                assert!(r.y >= sb.y && r.bottom() <= sb.bottom());
                assert!(r.w > 0 && r.h > 0);
            }
        }
        for h in [Hit::SidebarToggle, Hit::SidebarZone] {
            assert!(is_sidebar_hit(&h));
            assert_eq!(hover_region(&h), HoverRegion::Chrome);
        }
        assert!(!is_sidebar_hit(&Hit::CollectionLiked));
        assert_eq!(hover_region(&Hit::CollectionLiked), HoverRegion::Content);
    }

    #[test]
    fn retain_outside_keeps_sidebar_and_player_hits() {
        let mut h = Hits::default();
        let content = Rect::new(232, 56, 948, 620);
        h.add(Rect::new(10, 100, 200, 40), Hit::SidebarSettings);
        h.add(Rect::new(500, 100, 400, 40), Hit::TrackRow { index: 3 });
        h.add(Rect::new(10, 700, 1100, 60), Hit::PlayPause);
        h.retain_outside(content);
        assert_eq!(h.hit(20, 110), Some(&Hit::SidebarSettings));
        assert_eq!(h.hit(20, 700), Some(&Hit::PlayPause));
        assert_eq!(h.hit(600, 110), None);
        assert_eq!(h.0.len(), 2);
    }

    #[test]
    fn settings_layout_cards_do_not_overlap() {
        for dpi in [96u32, 120, 144] {
            let c = content_rect(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi);
            let l = settings_layout(c, dpi, 0);
            let a = settings_area(c, dpi);
            let cards = [
                l.mini, l.viz[0], l.viz[1], l.viz[2], l.viz_delay, l.tonearms, l.snow, l.sound, l.tray,
                l.cache, l.ai, l.import, l.year, l.about,
            ];
            for card in cards.iter().chain(l.headers.iter()) {
                assert!(card.x >= c.x && card.right() <= c.right(), "card escapes content: {card:?}");
                assert!(card.w > 0 && card.h > 0, "empty rect: {card:?}");
            }
            // Vertical order: header 0, mini, 3 visualizers, delay, tonearms,
            // header 1, sound, header 2, tray, header 3, cache, header 4, AI,
            // header 5, import, header 6, year, about.
            let order = [
                l.headers[0], l.mini, l.viz[0], l.viz[1], l.viz[2], l.viz_delay,
                l.tonearms, l.snow, l.headers[1], l.sound, l.headers[2], l.tray, l.headers[3], l.cache,
                l.headers[4], l.ai, l.headers[5], l.import, l.headers[6], l.year, l.about,
            ];
            for pair in order.windows(2) {
                assert!(pair[0].bottom() <= pair[1].y, "settings blocks overlap: {:?} then {:?}", pair[0], pair[1]);
            }
            assert!(l.about.bottom() <= a.y + l.total_h, "about must be inside total height");
            assert_eq!(l.snow.h, s(66, dpi));
            assert!(l.snow_toggle.x >= l.snow.x && l.snow_toggle.right() <= l.snow.right());
            assert!(l.snow_toggle.y >= l.snow.y && l.snow_toggle.bottom() <= l.snow.bottom());
            assert_eq!(l.sound.h, s(SOUND_CARD_H, dpi));
            assert_eq!(l.viz[0].h, s(VIZ_CARD_H, dpi));
            assert_eq!(l.mini.h, s(132, dpi));
            assert!(l.mini_toggle.x >= l.mini.x && l.mini_toggle.right() <= l.mini.right(), "mini toggle escapes card: {:?}", l.mini_toggle);
            assert!(l.mini_toggle.y >= l.mini.y && l.mini_toggle.bottom() <= l.mini.bottom());
            assert!(
                l.mini_toggle.bottom() <= l.mini_track.y
                    || l.mini_toggle.right() <= l.mini_track.x
                    || l.mini_track.right() <= l.mini_toggle.x,
                "mini toggle overlaps slider: {:?} {:?}",
                l.mini_toggle,
                l.mini_track
            );
            assert!(l.mini_track.x >= l.mini.x && l.mini_track.right() <= l.mini.right());
            assert!(l.mini_track.y >= l.mini.y && l.mini_track.bottom() <= l.mini.bottom());
            // Все карточки достижимы прокруткой (на 1180×760 появляется скролл).
            let max_scroll = (l.total_h - a.h).max(0);
            let scrolled = settings_layout(c, dpi, max_scroll);
            assert!(scrolled.about.bottom() <= a.y + a.h, "about must be reachable by scrolling");
            let step = l.ai_edits[1].y - l.ai_edits[0].y;
            assert!(step > 0 && step == l.ai_edits[2].y - l.ai_edits[1].y);
            assert_eq!(l.import.h, s(IMPORT_CARD_H, dpi));
            assert!(l.import_edit.x >= l.import.x && l.import_edit.right() <= l.import_btn.x);
            assert!(l.import_btn.right() <= l.import.right());
            for field in [l.import_edit, l.import_btn] {
                assert!(field.y >= l.import.y && field.bottom() <= l.import.bottom(), "import control escapes card: {field:?}");
            }
            for e in l.ai_edits {
                assert!(e.x >= l.ai.x && e.right() <= l.ai.right(), "edit escapes AI card: {e:?}");
                assert!(e.y >= l.ai.y && e.bottom() <= l.ai.bottom(), "edit escapes AI card vertically: {e:?}");
                assert!(e.h >= 16, "edit too short: {e:?}");
            }
            // Tray and Discord toggles sit side by side inside the tray card.
            assert!(l.tray_toggle.x >= l.tray.x && l.discord_toggle.right() <= l.tray.right());
            assert!(l.tray_toggle.right() <= l.discord_toggle.x, "toggles overlap: {:?} {:?}", l.tray_toggle, l.discord_toggle);
            assert!(l.tray_toggle.y >= l.tray.y && l.tray_toggle.bottom() <= l.tray.bottom());
            assert!(l.discord_toggle.y == l.tray_toggle.y && l.discord_toggle.h == l.tray_toggle.h);
            // Visualizer card controls stay inside the card and do not overlap.
            for p in 0..3 {
                let vc = l.viz[p];
                let pad = s(16, dpi);
                for i in 0..VIZ_STYLES_COUNT {
                    let r = l.viz_styles[p][i];
                    assert!(r.x >= vc.x && r.right() <= vc.right() - pad, "style pill escapes card: {r:?} in {vc:?}");
                    assert!(r.y >= vc.y && r.bottom() <= l.viz_tracks[p].y, "style pill overlaps slider: {r:?}");
                    if i > 0 {
                        assert!(l.viz_styles[p][i - 1].right() < r.x, "style pills touch: {:?} {:?}", l.viz_styles[p][i - 1], r);
                    }
                }
                let tr = l.viz_tracks[p];
                assert!(tr.x >= vc.x && tr.right() <= vc.right() - pad, "slider escapes card: {tr:?}");
                assert!(tr.y >= vc.y && tr.bottom() <= vc.bottom(), "slider escapes card vertically: {tr:?}");
                assert!(vc.right() - pad - tr.right() >= s(52, dpi), "value label needs room right of the slider");
            }
            // Delay card: slider track inside the card, room for the value label.
            let dc = l.viz_delay;
            assert_eq!(dc.h, s(96, dpi));
            let dtr = l.viz_delay_track;
            let dpad = s(16, dpi);
            assert!(dtr.x >= dc.x && dtr.right() <= dc.right() - dpad, "delay track escapes card: {dtr:?} in {dc:?}");
            assert!(dtr.y >= dc.y && dtr.bottom() <= dc.bottom(), "delay track escapes card vertically: {dtr:?}");
            assert!(dc.right() - dpad - dtr.right() >= s(72, dpi), "delay value label needs room right of the track");
            let scrolled = settings_layout(c, dpi, 50);
            assert_eq!(scrolled.cache.y, l.cache.y - 50);
            assert_eq!(scrolled.headers[0].y, l.headers[0].y - 50);
        }
    }

    #[test]
    fn settings_tonearm_grid_inside_card_without_overlaps() {
        use crate::ui::draw::TONEARM_SKINS;
        for dpi in [96u32, 120, 144] {
            let c = content_rect(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi);
            let l = settings_layout(c, dpi, 0);
            let a = settings_area(c, dpi);
            assert_eq!(l.tonearm_cards.len(), TONEARM_SKINS.len());
            assert!(l.tonearms.bottom() < l.headers[1].y, "tonearms card overlaps sound header");
            assert!(l.about.bottom() <= a.y + l.total_h, "about must fit total height");
            let tc = l.tonearms;
            for (i, card) in l.tonearm_cards.iter().enumerate() {
                assert!(card.x >= tc.x && card.right() <= tc.right(), "card {i} escapes horizontally: {card:?}");
                assert!(card.y >= tc.y && card.bottom() <= tc.bottom(), "card {i} escapes vertically: {card:?}");
                assert!(card.w > 0 && card.h > 0, "empty tonearm card {i}: {card:?}");
                for (j, other) in l.tonearm_cards.iter().enumerate().skip(i + 1) {
                    let overlap = card.x < other.right()
                        && other.x < card.right()
                        && card.y < other.bottom()
                        && other.y < card.bottom();
                    assert!(!overlap, "tonearm cards {i} and {j} overlap: {card:?} {other:?}");
                }
            }
            // 13 скинов в 5 колонок = 3 ряда, все достижимы прокруткой.
            let max_scroll = (l.total_h - a.h).max(0);
            let scrolled = settings_layout(c, dpi, max_scroll);
            assert!(scrolled.tonearm_cards.iter().all(|r| r.bottom() <= scrolled.tonearms.bottom()));
        }
    }

    #[test]
    fn viz_strength_from_track_x_bipolar() {
        let tr = Rect::new(100, 200, 400, 30);
        assert_eq!(viz_strength_from_track_x(tr, 100), -100);
        assert_eq!(viz_strength_from_track_x(tr, 0), -100);
        assert_eq!(viz_strength_from_track_x(tr, 500), 100);
        assert_eq!(viz_strength_from_track_x(tr, 900), 100);
        assert_eq!(viz_strength_from_track_x(tr, 300), 0);
        assert_eq!(viz_strength_from_track_x(tr, 100 + 52), -75);
        assert_eq!(viz_strength_from_track_x(tr, 100 + 197), 0);
        for x in (100..=500).step_by(7) {
            let v = viz_strength_from_track_x(tr, x);
            assert_eq!(v % 5, 0);
            assert!((-100..=100).contains(&v));
        }
        // New settings hits repaint the content area on hover.
        for h in [
            Hit::VizStyle { place: 0, style: 1 },
            Hit::VizStyle { place: 2, style: 5 },
            Hit::VizStrength(0),
            Hit::VizStrength(2),
        ] {
            assert_eq!(hover_region(&h), HoverRegion::Content, "{h:?}");
        }
        let mut hits = Hits::default();
        let r = l_strength_rect();
        hits.add(r, Hit::VizStrength(1));
        assert_eq!(hits.hit(110, 215), Some(&Hit::VizStrength(1)));
    }

    fn l_strength_rect() -> Rect {
        Rect::new(100, 200, 400, 30)
    }

    #[test]
    fn viz_delay_from_track_x_clamps_and_steps_10() {
        let tr = Rect::new(100, 200, 300, 30);
        assert_eq!(viz_delay_from_track_x(tr, 100), 0);
        assert_eq!(viz_delay_from_track_x(tr, 0), 0);
        assert_eq!(viz_delay_from_track_x(tr, 1000), 300);
        assert_eq!(viz_delay_from_track_x(tr, 250), 150);
        assert_eq!(viz_delay_from_track_x(tr, 100 + 15), 20);
        assert_eq!(viz_delay_from_track_x(tr, 100 + 50), 50);
        assert_eq!(viz_delay_from_track_x(tr, 100 + 300), 300);
        assert_eq!(viz_delay_from_track_x(tr, 100 + 153), 150);
        for x in (100..=400).step_by(7) {
            let v = viz_delay_from_track_x(tr, x);
            assert_eq!(v % 10, 0);
            assert!(v <= 300);
        }
        assert_eq!(hover_region(&Hit::VizDelaySlider), HoverRegion::Content);
    }

    #[test]
    fn vibe_layout_fits_and_orders_parts() {
        for dpi in [96u32, 120, 144] {
            let c = layout(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi).content;
            let by = crate::ui::wave_buttons_top(c, dpi);
            let l = vibe_layout(c, dpi, by);
            assert!(l.tab.y >= by + s(30, dpi) + s(16, dpi), "strip must clear the header buttons");
            assert!(l.tab.bottom() <= l.panel.y);
            assert!(l.headline.y >= l.panel.y && l.headline.bottom() <= l.edit_frame.y);
            assert!(l.edit_frame.bottom() <= l.hint.y);
            assert!(l.hint.bottom() <= l.tabs[0].y && l.hint.bottom() <= l.submit.y);
            for t in &l.tabs {
                assert!(t.right() <= l.submit.x, "preset tab {t:?} overlaps the submit button");
                assert!(t.bottom() <= l.cards.y);
            }
            assert!(l.submit.right() <= l.panel.right());
            assert!(l.cards.h >= s(48, dpi), "a whole preset card row must be visible");
            assert!(l.arrow_up.right() <= l.panel.right() && l.arrow_down.bottom() <= l.panel.bottom());
            assert!(l.cards.bottom() <= l.panel.bottom());
            assert!(l.rows_top_open >= l.panel.bottom());
            assert!(l.rows_top_closed >= l.tab.bottom());
            assert!(l.rows_top_open < c.bottom(), "track rows must keep some room at 1180x760");
            assert!(l.panel_h == l.panel.h);
        }
    }

    #[test]
    fn vibe_presets_cover_every_tab() {
        assert_eq!(VIBE_PRESETS.len(), VIBE_TABS.len());
        for (tab, sets) in VIBE_PRESETS.iter().enumerate() {
            assert!(sets.len() > VIBE_CARD_COLS, "tab {tab} needs more than one row for the arrows");
            assert!(sets.len() >= VIBE_CARD_COLS);
            for p in *sets {
                assert!(!p.title.trim().is_empty() && !p.prompt.trim().is_empty());
            }
        }
        assert!(!VIBE_HEADLINE.is_empty() && VIBE_HEADLINE.contains("Экспериментальная функция"));
    }

    #[test]
    fn mini_layout_scales_with_size() {
        let l = mini_layout(96, 236);
        assert_eq!((l.w, l.h), (390, 264));
        assert_eq!(l.sleeve, Rect::new(10, 14, 236, 236));
        assert_eq!((l.disc_cx, l.disc_cx_in, l.disc_cy, l.disc_r), (268, 164, 132, 108));
        assert_eq!(l.play, Rect::new(277, 109, 46, 46));
        assert_eq!(l.next, Rect::new(280, 62, 40, 40));
        assert_eq!(l.like, Rect::new(280, 162, 40, 40));
        assert_eq!(l.close, Rect::new(212, 22, 26, 26));
        let small = mini_layout(96, 150);
        let big = mini_layout(96, 420);
        assert!(small.w < l.w && l.w < big.w && small.h < l.h && l.h < big.h);
        assert_eq!(small.sleeve.w, 150);
        assert_eq!(big.sleeve.w, 420);
        for px in [MINI_SIZE_MIN, 236, MINI_SIZE_MAX] {
            for dpi in [96u32, 120, 144] {
                let l = mini_layout(dpi, px);
                assert!(l.sleeve.x >= 0 && l.sleeve.y >= 0 && l.sleeve.right() <= l.w && l.sleeve.bottom() <= l.h);
                assert!(l.disc_cx_in < l.disc_cx);
                assert!(l.disc_cx + l.disc_r + mini_shadow_margin(dpi, l.disc_r) <= l.w);
                assert!(l.disc_cx_in + l.disc_r <= l.w);
                assert!(l.disc_cy + l.disc_r <= l.h);
                let center = |r: Rect| (r.x + r.w / 2, r.y + r.h / 2);
                for (r, name) in [(l.play, "play"), (l.next, "next"), (l.like, "like")] {
                    let (cx, cy) = center(r);
                    let dx = (cx - l.disc_cx) as f32;
                    let dy = (cy - l.disc_cy) as f32;
                    let dist = (dx * dx + dy * dy).sqrt() + r.w as f32 / 2.0;
                    assert!(dist <= l.disc_r as f32 + 1.0, "{name} button escapes disc at dpi {dpi}, px {px}");
                    assert!(r.x >= l.sleeve.right(), "{name} button is hidden under the sleeve");
                }
                assert!(l.next.bottom() < l.play.y && l.play.bottom() < l.like.y);
                assert!(l.close.x >= l.sleeve.x && l.close.right() <= l.sleeve.right());
                assert!(l.close.y >= l.sleeve.y && l.close.bottom() <= l.sleeve.bottom());
                let overlaps = |a: Rect, b: Rect| a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom();
                assert!(!overlaps(l.close, l.play) && !overlaps(l.close, l.next) && !overlaps(l.close, l.like));
            }
        }
    }

    #[test]
    fn mini_disc_visible_fraction_is_about_60_playing_and_12_at_rest() {
        for dpi in [96u32, 120, 144] {
            let l = mini_layout(dpi, 236);
            let frac = |cx: i32| (cx + l.disc_r - l.sleeve.right()) as f32 / (2.0 * l.disc_r as f32);
            let (a, b) = (frac(l.disc_cx_in), frac(l.disc_cx));
            assert!((0.10..=0.15).contains(&a), "rest visible {a}");
            assert!((0.55..=0.65).contains(&b), "playing visible {b}");
        }
    }

    #[test]
    fn mini_size_from_track_x_maps_and_snaps() {
        let tr = Rect::new(100, 200, 300, 32);
        assert_eq!(mini_size_from_track_x(tr, tr.x), MINI_SIZE_MIN);
        assert_eq!(mini_size_from_track_x(tr, tr.right()), MINI_SIZE_MAX);
        let mid = mini_size_from_track_x(tr, tr.x + tr.w / 2);
        assert!((284..=288).contains(&mid), "midpoint should be ~285, got {mid}");
        assert_eq!(mid % 2, 0, "size snaps to even DIP");
        assert_eq!(mini_size_from_track_x(tr, tr.x - 100), MINI_SIZE_MIN);
        assert_eq!(mini_size_from_track_x(tr, tr.right() + 100), MINI_SIZE_MAX);
    }
}
