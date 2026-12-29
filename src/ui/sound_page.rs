//! Карточка «Звук» в настройках: вкладки, тумблеры, ползунки и пилюли-выборы.
//! Здесь только отрисовка и чистая математика параметров; изменения настроек
//! применяет `App` в `mod.rs`.

use super::draw::{Font, G, TextFlags};
use super::theme::{self, s};
use super::widgets::{self, Hit};
use super::{App, Rect};
use crate::audio_fx::{self, FxSettings};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SoundTab {
    Overview = 0,
    Equalizer,
    Tone,
    Bass,
    Clarity,
    Stereo,
    Headphones,
    Reverb,
    Surround,
    Dynamics,
}

impl SoundTab {
    pub fn from_u8(i: u8) -> Self {
        match i {
            1 => SoundTab::Equalizer,
            2 => SoundTab::Tone,
            3 => SoundTab::Bass,
            4 => SoundTab::Clarity,
            5 => SoundTab::Stereo,
            6 => SoundTab::Headphones,
            7 => SoundTab::Reverb,
            8 => SoundTab::Surround,
            9 => SoundTab::Dynamics,
            _ => SoundTab::Overview,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Строка ползунка, запомненная при отрисовке для перетаскивания.
#[derive(Clone, Copy, Debug)]
pub struct SoundRow {
    pub id: u16,
    pub track: Rect,
}

#[derive(Clone, Copy, Debug)]
pub struct Meta {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub label: &'static str,
}

const EQ_LABELS: [&str; 10] = [
    "31 Гц", "62 Гц", "125 Гц", "250 Гц", "500 Гц", "1 кГц", "2 кГц", "4 кГц", "8 кГц", "16 кГц",
];

/// Метаданные параметра по стабильному id (для ползунков).
pub fn param_meta(id: u16) -> Option<Meta> {
    let m = match id {
        1 => Meta { min: -12.0, max: 12.0, step: 0.5, label: "Предусиление" },
        10..=19 => Meta {
            min: -12.0,
            max: 12.0,
            step: 0.5,
            label: EQ_LABELS[(id - 10) as usize],
        },
        20 => Meta { min: -15.0, max: 15.0, step: 0.5, label: "Низкие частоты" },
        21 => Meta { min: 40.0, max: 200.0, step: 5.0, label: "Частота низа" },
        22 => Meta { min: -15.0, max: 15.0, step: 0.5, label: "Высокие частоты" },
        23 => Meta { min: 4000.0, max: 16000.0, step: 500.0, label: "Частота верха" },
        30 => Meta { min: 0.0, max: 18.0, step: 0.5, label: "Усиление баса" },
        31 => Meta { min: 40.0, max: 160.0, step: 5.0, label: "Частота бас-буста" },
        32 => Meta { min: 0.5, max: 3.0, step: 0.1, label: "Добротность" },
        33 => Meta { min: 0.0, max: 100.0, step: 5.0, label: "Доля сабвуфера" },
        40 => Meta { min: 0.0, max: 12.0, step: 0.5, label: "Ясность" },
        41 => Meta { min: 1500.0, max: 8000.0, step: 250.0, label: "Частота ясности" },
        50 => Meta { min: 0.0, max: 200.0, step: 5.0, label: "Стереоширина" },
        51 => Meta { min: 60.0, max: 300.0, step: 10.0, label: "Моно ниже" },
        60 => Meta { min: 400.0, max: 1200.0, step: 25.0, label: "Частота среза" },
        61 => Meta { min: 0.0, max: 15.0, step: 0.5, label: "Уровень crossfeed" },
        62 => Meta { min: 0.0, max: 1.5, step: 0.05, label: "Межканальная задержка" },
        63 => Meta { min: 0.0, max: 100.0, step: 5.0, label: "Прямой сигнал" },
        70 => Meta { min: 0.0, max: 20.0, step: 0.5, label: "Задержка левого" },
        71 => Meta { min: 0.0, max: 20.0, step: 0.5, label: "Задержка правого" },
        80 => Meta { min: 10.0, max: 1000.0, step: 5.0, label: "Объём помещения" },
        81 => Meta { min: 5.0, max: 36.0, step: 1.0, label: "Ширина поля" },
        82 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Поглощение" },
        83 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Реверберация" },
        84 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Прямой звук" },
        85 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Предзадержка" },
        86 => Meta { min: 0.2, max: 8.0, step: 0.1, label: "Время затухания" },
        90 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Сила окружения" },
        91 => Meta { min: 0.0, max: 30.0, step: 1.0, label: "Задержка окружения" },
        100 => Meta { min: -40.0, max: 0.0, step: 1.0, label: "Порог" },
        101 => Meta { min: 1.0, max: 10.0, step: 0.5, label: "Сжатие" },
        102 => Meta { min: 1.0, max: 100.0, step: 1.0, label: "Атака" },
        103 => Meta { min: 20.0, max: 1000.0, step: 10.0, label: "Восстановление" },
        104 => Meta { min: 0.0, max: 12.0, step: 1.0, label: "Мягкость колена" },
        105 => Meta { min: 0.0, max: 18.0, step: 0.5, label: "Компенсация" },
        106 => Meta { min: 0.0, max: 100.0, step: 1.0, label: "Подъём тихого" },
        110 => Meta { min: -6.0, max: 0.0, step: 0.5, label: "Порог лимитера" },
        111 => Meta { min: 20.0, max: 500.0, step: 5.0, label: "Восстановление лимитера" },
        112 => Meta { min: -12.0, max: 12.0, step: 0.5, label: "Выходной уровень" },
        _ => return None,
    };
    Some(m)
}

pub fn fx_get(fx: &FxSettings, id: u16) -> f32 {
    match id {
        1 => fx.preamp_db,
        10..=19 => fx.eq_gains[(id - 10) as usize],
        20 => fx.bass_gain_db,
        21 => fx.bass_freq_hz,
        22 => fx.treble_gain_db,
        23 => fx.treble_freq_hz,
        30 => fx.bb_gain_db,
        31 => fx.bb_freq_hz,
        32 => fx.bb_q,
        33 => fx.bb_mix_pct,
        40 => fx.clarity_gain_db,
        41 => fx.clarity_freq_hz,
        50 => fx.width_pct,
        51 => fx.bass_mono_hz,
        60 => fx.cf_fc_hz,
        61 => fx.cf_level_db,
        62 => fx.cf_delay_ms,
        63 => fx.cf_dry_pct,
        70 => fx.delay_left_ms,
        71 => fx.delay_right_ms,
        80 => fx.rev_room_size,
        81 => fx.rev_field,
        82 => fx.rev_damping,
        83 => fx.rev_wet_pct,
        84 => fx.rev_dry_pct,
        85 => fx.rev_predelay_ms,
        86 => fx.rev_decay_s,
        90 => fx.sur_strength,
        91 => fx.sur_delay_ms,
        100 => fx.comp_threshold_db,
        101 => fx.comp_ratio,
        102 => fx.comp_attack_ms,
        103 => fx.comp_release_ms,
        104 => fx.comp_knee_db,
        105 => fx.comp_makeup_db,
        106 => fx.boost_strength,
        110 => fx.lim_threshold_db,
        111 => fx.lim_release_ms,
        112 => fx.out_gain_db,
        _ => 0.0,
    }
}

/// Клампит значение к диапазону параметра и округляет к шагу.
pub fn clamp_param(id: u16, v: f32) -> f32 {
    let Some(m) = param_meta(id) else { return 0.0 };
    if !v.is_finite() {
        return m.min;
    }
    let v = v.clamp(m.min, m.max);
    let steps = ((v - m.min) / m.step).round();
    let rounded = m.min + steps * m.step;
    // Убираем хвосты вида 0.30000001.
    let r = (rounded * 1000.0).round() / 1000.0;
    r.clamp(m.min, m.max)
}

/// Записывает параметр с клампом и округлением к шагу.
pub fn fx_set(fx: &mut FxSettings, id: u16, v: f32) -> bool {
    if param_meta(id).is_none() {
        return false;
    }
    let v = clamp_param(id, v);
    match id {
        1 => fx.preamp_db = v,
        10..=19 => fx.eq_gains[(id - 10) as usize] = v,
        20 => fx.bass_gain_db = v,
        21 => fx.bass_freq_hz = v,
        22 => fx.treble_gain_db = v,
        23 => fx.treble_freq_hz = v,
        30 => fx.bb_gain_db = v,
        31 => fx.bb_freq_hz = v,
        32 => fx.bb_q = v,
        33 => fx.bb_mix_pct = v,
        40 => fx.clarity_gain_db = v,
        41 => fx.clarity_freq_hz = v,
        50 => fx.width_pct = v,
        51 => fx.bass_mono_hz = v,
        60 => fx.cf_fc_hz = v,
        61 => fx.cf_level_db = v,
        62 => fx.cf_delay_ms = v,
        63 => fx.cf_dry_pct = v,
        70 => fx.delay_left_ms = v,
        71 => fx.delay_right_ms = v,
        80 => fx.rev_room_size = v,
        81 => fx.rev_field = v,
        82 => fx.rev_damping = v,
        83 => fx.rev_wet_pct = v,
        84 => fx.rev_dry_pct = v,
        85 => fx.rev_predelay_ms = v,
        86 => fx.rev_decay_s = v,
        90 => fx.sur_strength = v,
        91 => fx.sur_delay_ms = v,
        100 => fx.comp_threshold_db = v,
        101 => fx.comp_ratio = v,
        102 => fx.comp_attack_ms = v,
        103 => fx.comp_release_ms = v,
        104 => fx.comp_knee_db = v,
        105 => fx.comp_makeup_db = v,
        106 => fx.boost_strength = v,
        110 => fx.lim_threshold_db = v,
        111 => fx.lim_release_ms = v,
        112 => fx.out_gain_db = v,
        _ => return false,
    }
    true
}

pub fn fx_bool_get(fx: &FxSettings, id: u16) -> Option<bool> {
    Some(match id {
        200 => fx.enabled,
        201 => fx.eq_enabled,
        202 => fx.auto_preamp,
        203 => fx.bass_enabled,
        204 => fx.treble_enabled,
        205 => fx.bb_enabled,
        206 => fx.clarity_enabled,
        207 => fx.width_enabled,
        208 => fx.bass_mono_enabled,
        209 => fx.delay_enabled,
        210 => fx.cf_enabled,
        211 => fx.rev_enabled,
        212 => fx.sur_enabled,
        213 => fx.comp_enabled,
        214 => fx.boost_enabled,
        215 => fx.lim_enabled,
        _ => return None,
    })
}

/// Переключает булев параметр; возвращает новое значение.
pub fn fx_toggle(fx: &mut FxSettings, id: u16) -> Option<bool> {
    let cur = fx_bool_get(fx, id)?;
    let next = !cur;
    match id {
        200 => fx.enabled = next,
        201 => fx.eq_enabled = next,
        202 => fx.auto_preamp = next,
        203 => fx.bass_enabled = next,
        204 => fx.treble_enabled = next,
        205 => fx.bb_enabled = next,
        206 => fx.clarity_enabled = next,
        207 => fx.width_enabled = next,
        208 => fx.bass_mono_enabled = next,
        209 => fx.delay_enabled = next,
        210 => fx.cf_enabled = next,
        211 => fx.rev_enabled = next,
        212 => fx.sur_enabled = next,
        213 => fx.comp_enabled = next,
        214 => fx.boost_enabled = next,
        215 => fx.lim_enabled = next,
        _ => return None,
    }
    Some(next)
}

pub fn fmt_value(id: u16, v: f32) -> String {
    let i = v.round() as i32;
    match id {
        1 | 10..=19 | 20 | 22 | 30 | 40 | 105 | 112 => format!("{:+.1} дБ", v),
        21 | 23 | 31 | 41 | 51 | 60 => format!("{} Гц", i),
        32 => format!("{:.1}", v),
        33 | 50 | 63 | 82 | 83 | 84 | 90 | 106 => format!("{} %", i),
        61 => format!("{:.1} дБ", v),
        62 => format!("{:.2} мс", v),
        70 | 71 => format!("{:.1} мс", v),
        80 => format!("{} м³", i),
        81 => format!("{} м", i),
        85 | 91 | 102 | 103 | 111 => format!("{} мс", i),
        86 => format!("{:.1} с", v),
        100 => format!("{} дБ", i),
        101 => format!("{:.1}:1", v),
        104 => format!("{} дБ", i),
        110 => format!("{:.1} дБ", v),
        _ => format!("{:.1}", v),
    }
}

/// Значение ползунка по координате курсора: края дают min/max, шаг соблюдается.
pub fn slider_value(track: Rect, x: i32, meta: &Meta) -> f32 {
    let w = track.w.max(1) as f32;
    let frac = ((x - track.x) as f32 / w).clamp(0.0, 1.0);
    let raw = meta.min + frac * (meta.max - meta.min);
    let steps = ((raw - meta.min) / meta.step).round();
    let v = meta.min + steps * meta.step;
    ((v * 1000.0).round() / 1000.0).clamp(meta.min, meta.max)
}

pub const BB_LABELS: [&str; 3] = ["Шелф", "Пик", "Сабвуфер"];
pub const CF_LABELS: [&str; 3] = ["Chu Moy", "Jan Meier", "Свой"];
pub const REV_LABELS: [&str; 8] = [
    "Комната", "Ванная", "Зал", "Аудитория", "Стадион", "Пещера", "Собор", "Свой",
];
pub const SUR_LABELS: [&str; 3] = ["Широкое стерео", "Дифференциальное", "Полевое"];

pub fn choice_index(fx: &FxSettings, group: u8) -> usize {
    let (list, cur): (&[(&str, &str)], &str) = match group {
        1 => (audio_fx::BB_MODES, fx.bb_mode.as_str()),
        2 => (audio_fx::CF_PRESETS, fx.cf_preset.as_str()),
        3 => (audio_fx::REV_PRESETS, fx.rev_preset.as_str()),
        4 => (audio_fx::SUR_MODES, fx.sur_mode.as_str()),
        _ => return 0,
    };
    list.iter().position(|(id, _)| *id == cur).unwrap_or(0)
}

/// Выбор пилюли: группа 1 — режим Bass Boost, 2 — crossfeed, 3 — реверб,
/// 4 — режим окружения. Возвращает false для неизвестной группы/индекса.
pub fn apply_choice(fx: &mut FxSettings, group: u8, idx: usize) -> bool {
    match group {
        1 => {
            let Some((id, _)) = audio_fx::BB_MODES.get(idx) else { return false };
            fx.bb_mode = (*id).to_string();
        }
        2 => {
            let Some((id, _)) = audio_fx::CF_PRESETS.get(idx) else { return false };
            if *id == "custom" {
                fx.cf_preset = "custom".to_string();
            } else {
                audio_fx::set_cf_preset(fx, id);
            }
        }
        3 => {
            let Some((id, _)) = audio_fx::REV_PRESETS.get(idx) else { return false };
            if *id == "custom" {
                fx.rev_preset = "custom".to_string();
            } else {
                audio_fx::set_rev_preset(fx, id);
            }
        }
        4 => {
            let Some((id, _)) = audio_fx::SUR_MODES.get(idx) else { return false };
            fx.sur_mode = (*id).to_string();
        }
        _ => return false,
    }
    true
}

#[derive(Clone, Copy)]
enum Ctl {
    Toggle(u16, &'static str),
    Slider(u16),
    Choice(u8, &'static str, &'static [&'static str]),
}

fn tab_controls(tab: SoundTab) -> Vec<Ctl> {
    use Ctl::*;
    match tab {
        SoundTab::Overview => Vec::new(),
        SoundTab::Equalizer => {
            let mut v = vec![
                Toggle(201, "Эквалайзер"),
                Toggle(202, "Авто-предусиление (защита от перегруза)"),
                Slider(1),
            ];
            for id in 10..=19 {
                v.push(Slider(id));
            }
            v
        }
        SoundTab::Tone => vec![
            Toggle(203, "Низкие частоты"),
            Slider(20),
            Slider(21),
            Toggle(204, "Высокие частоты"),
            Slider(22),
            Slider(23),
        ],
        SoundTab::Bass => vec![
            Toggle(205, "Bass Boost"),
            Choice(1, "Режим", &BB_LABELS),
            Slider(30),
            Slider(31),
            Slider(32),
            Slider(33),
            Toggle(208, "Моно-бас"),
            Slider(51),
        ],
        SoundTab::Clarity => vec![Toggle(206, "Clarity"), Slider(40), Slider(41)],
        SoundTab::Stereo => vec![
            Toggle(207, "Ширина стерео"),
            Slider(50),
            Toggle(209, "Задержка каналов (сцена)"),
            Slider(70),
            Slider(71),
        ],
        SoundTab::Headphones => vec![
            Toggle(210, "Crossfeed"),
            Choice(2, "Пресет", &CF_LABELS),
            Slider(60),
            Slider(61),
            Slider(62),
            Slider(63),
        ],
        SoundTab::Reverb => vec![
            Toggle(211, "Реверберация"),
            Choice(3, "Обстановка", &REV_LABELS),
            Slider(80),
            Slider(81),
            Slider(82),
            Slider(86),
            Slider(85),
            Slider(83),
            Slider(84),
        ],
        SoundTab::Surround => vec![
            Toggle(212, "Окружение"),
            Choice(4, "Тип", &SUR_LABELS),
            Slider(90),
            Slider(91),
        ],
        SoundTab::Dynamics => vec![
            Toggle(213, "Компрессор"),
            Slider(100),
            Slider(101),
            Slider(102),
            Slider(103),
            Slider(104),
            Slider(105),
            Toggle(214, "Dynamic Boost (подъём тихого)"),
            Slider(106),
            Toggle(215, "Лимитер"),
            Slider(110),
            Slider(111),
            Slider(112),
        ],
    }
}

fn sf(px: i32, dpi: u32) -> f32 {
    (px as f64 * dpi as f64 / 96.0) as f32
}

fn clipped(r: Rect, clip: Rect) -> Option<Rect> {
    let x0 = r.x.max(clip.x);
    let y0 = r.y.max(clip.y);
    let x1 = r.right().min(clip.right());
    let y1 = r.bottom().min(clip.bottom());
    if x1 > x0 && y1 > y0 {
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

fn push_hit(hits: &mut widgets::Hits, r: Rect, clip: Rect, hit: Hit) {
    if let Some(c) = clipped(r, clip) {
        hits.add(c, hit);
    }
}

fn draw_toggle(
    app: &mut App,
    g: &G,
    card: Rect,
    row: Rect,
    id: u16,
    label: &str,
    on: bool,
    dpi: u32,
    area: Rect,
    f_body: &Font,
) {
    let p = s(16, dpi);
    let label_w = ((card.w * 36 / 100).max(s(150, dpi))).min(row.w);
    let hit = Hit::SoundToggle(id);
    let amt = app.hover_amt(&hit);
    g.text(
        label,
        f_body,
        Rect::new(row.x + p, row.y, label_w, row.h),
        theme::TEXT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );
    let pw = s(44, dpi);
    let ph = s(24, dpi);
    let pill = Rect::new(row.right() - p - pw, row.y + (row.h - ph) / 2, pw, ph);
    let bg = if on {
        theme::mix(theme::ACCENT, theme::ACCENT_HOVER, amt)
    } else {
        theme::mix(theme::BORDER, theme::CARD_HOVER, amt)
    };
    g.fill_round(pill, ph as f32 / 2.0, bg);
    let kr = s(8, dpi);
    let kx = if on { pill.right() - s(4, dpi) - kr } else { pill.x + s(4, dpi) + kr };
    let ky = pill.y + pill.h / 2;
    g.fill_ellipse(
        Rect::new(kx - kr, ky - kr, kr * 2, kr * 2),
        if on { theme::ON_ACCENT } else { theme::TEXT },
    );
    push_hit(&mut app.hits, row, area, hit);
}

fn draw_slider(
    app: &mut App,
    g: &G,
    card: Rect,
    row: Rect,
    id: u16,
    value: f32,
    dpi: u32,
    area: Rect,
    f_body: &Font,
) {
    let Some(m) = param_meta(id) else { return };
    let p = s(16, dpi);
    let label_w = ((card.w * 36 / 100).max(s(150, dpi))).min(row.w);
    let val_w = s(72, dpi);
    let hit = Hit::SoundSlider(id);
    let amt = app.hover_amt(&hit).max(if app.sound_drag.map(|(d, _)| d == id).unwrap_or(false) {
        1.0
    } else {
        0.0
    });
    g.text(
        m.label,
        f_body,
        Rect::new(row.x + p, row.y, label_w, row.h),
        theme::TEXT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );
    let track_x0 = row.x + p + label_w;
    let track_x1 = (row.right() - p - val_w).max(track_x0 + s(8, dpi));
    let track = Rect::new(track_x0, row.y, (track_x1 - track_x0).max(1), row.h);
    let val_rect = Rect::new(track_x1 + s(4, dpi), row.y, (row.right() - p - track_x1 - s(4, dpi)).max(0), row.h);
    let frac = ((value.clamp(m.min, m.max) - m.min) / (m.max - m.min)).clamp(0.0, 1.0);
    let tx0 = track.x + s(2, dpi);
    let tx1 = track.right() - s(2, dpi);
    let cy = row.y + row.h / 2;
    let line_h = s(4, dpi).max(2);
    g.fill_round(
        Rect::new(tx0, cy - line_h / 2, (tx1 - tx0).max(0), line_h),
        line_h as f32 / 2.0,
        0x33_FFFFFF,
    );
    let hx = tx0 + ((tx1 - tx0) as f32 * frac).round() as i32;
    if hx > tx0 {
        g.fill_round(
            Rect::new(tx0, cy - line_h / 2, hx - tx0, line_h),
            line_h as f32 / 2.0,
            theme::ACCENT,
        );
    }
    let hr = (s(8, dpi) as f32 * (1.0 + 0.125 * amt)).round() as i32;
    g.fill_ellipse(
        Rect::new(hx - hr, cy - hr, hr * 2, hr * 2),
        theme::mix(theme::ACCENT, theme::ACCENT_HOVER, amt),
    );
    let val = fmt_value(id, value);
    g.text(
        &val,
        f_body,
        val_rect,
        theme::TEXT_DIM,
        TextFlags::RIGHT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );
    app.sound_rows.push(SoundRow { id, track });
    push_hit(&mut app.hits, track, area, hit);
}

fn draw_choice(
    app: &mut App,
    g: &G,
    card: Rect,
    row: Rect,
    group: u8,
    label: &str,
    labels: &[&str],
    selected: usize,
    dpi: u32,
    area: Rect,
    f_body: &Font,
    f_pill: &Font,
) {
    let p = s(16, dpi);
    let label_w = ((card.w * 36 / 100).max(s(150, dpi))).min(row.w);
    g.text(
        label,
        f_body,
        Rect::new(row.x + p, row.y, label_w, row.h),
        theme::TEXT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );
    let ph = s(24, dpi);
    let py = row.y + (row.h - ph) / 2;
    let mut bx = row.x + p + label_w;
    let limit = row.right() - p;
    let gap = s(4, dpi);
    for (i, text) in labels.iter().enumerate() {
        let tw = g.measure_text(text, f_pill).0.ceil() as i32 + s(20, dpi);
        if bx + tw > limit && bx > row.x + p + label_w {
            // На узком окне не вылезаем за карточку: сжимаем отступы.
            break;
        }
        let r = Rect::new(bx, py, tw, ph);
        let hit = Hit::SoundChoice(group, i as u8);
        let amt = app.hover_amt(&hit);
        let active = i == selected;
        let bg = if active {
            theme::ACCENT
        } else {
            theme::mix(theme::PANEL, theme::CARD_HOVER, amt)
        };
        let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
        g.fill_round(r, ph as f32 / 2.0, bg);
        g.text(text, f_pill, r, fg, TextFlags::CENTER | TextFlags::VCENTER);
        push_hit(&mut app.hits, r, area, hit);
        bx += tw + gap;
    }
}

fn paint_overview(
    app: &mut App,
    g: &G,
    card: Rect,
    y0: i32,
    dpi: u32,
    area: Rect,
) {
    let fx = app.fx.clone();
    let p = s(16, dpi);
    let f_body = Font::new(sf(12, dpi), false);
    let f_pill = Font::new(sf(11, dpi), false);
    let f_hint = Font::new(sf(11, dpi), false);
    let row_h = s(42, dpi);
    let row = Rect::new(card.x, y0, card.w, row_h);
    draw_toggle(
        app,
        g,
        card,
        row,
        200,
        "Объёмный звук",
        fx.enabled,
        dpi,
        area,
        &f_body,
    );
    let mut y = y0 + row_h + s(6, dpi);

    // Пилюли пресетов (15 штук) с переносом по ширине.
    let pill_h = s(24, dpi);
    let gap_x = s(5, dpi);
    let gap_y = s(5, dpi);
    let mut px = card.x + p;
    let mut py = y;
    let limit = card.right() - p;
    for (idx, (id, title)) in audio_fx::PRESETS.iter().enumerate() {
        let tw = g.measure_text(title, &f_pill).0.ceil() as i32 + s(20, dpi);
        if px + tw > limit && px > card.x + p {
            px = card.x + p;
            py += pill_h + gap_y;
        }
        let r = Rect::new(px, py, tw, pill_h);
        let hit = Hit::SoundPreset(idx as u8);
        let amt = app.hover_amt(&hit);
        let active = fx.preset == *id;
        let bg = if active {
            theme::ACCENT
        } else {
            theme::mix(theme::PANEL, theme::CARD_HOVER, amt)
        };
        let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
        g.fill_round(r, pill_h as f32 / 2.0, bg);
        g.text(title, &f_pill, r, fg, TextFlags::CENTER | TextFlags::VCENTER);
        push_hit(&mut app.hits, r, area, hit);
        px += tw + gap_x;
    }
    y = py + pill_h + s(12, dpi);

    // Кнопка сброса на плоский пресет.
    let reset_label = "Сбросить на плоский";
    let rw = g.measure_text(reset_label, &f_body).0.ceil() as i32 + s(28, dpi);
    let rh = s(28, dpi);
    let rr = Rect::new(card.x + p, y, rw, rh);
    let hit = Hit::SoundReset;
    let amt = app.hover_amt(&hit);
    g.fill_round(
        rr,
        s(8, dpi) as f32,
        theme::mix(theme::PANEL, theme::CARD_HOVER, amt),
    );
    g.text(
        reset_label,
        &f_body,
        rr,
        theme::TEXT,
        TextFlags::CENTER | TextFlags::VCENTER,
    );
    push_hit(&mut app.hits, rr, area, hit);
    y += rh + s(12, dpi);

    let hint = "Пресет задаёт готовый набор, любой ползунок ниже переключит его на «Пользовательский».";
    g.text(
        hint,
        &f_hint,
        Rect::new(card.x + p, y, (card.w - p * 2).max(0), s(36, dpi)),
        theme::TEXT_DIM,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::WRAP | TextFlags::ELLIPSIS,
    );
}

/// Рисует карточку «Звук» целиком и регистрирует её хиты. `g` уже обрезан
/// областью прокрутки настроек в `paint_settings`.
pub fn paint_sound_card(app: &mut App, g: &G, card: Rect, dpi: u32) {
    app.sound_rows.clear();
    if card.w <= 0 || card.h <= 0 {
        return;
    }
    let area = widgets::settings_area(app.current_layout().content, dpi);
    let fx = app.fx.clone();
    let p = s(14, dpi);
    let tab_h = s(24, dpi);
    let gap_x = s(5, dpi);
    let gap_y = s(4, dpi);
    let f_tab = Font::new(sf(12, dpi), false);
    let f_body = Font::new(sf(12, dpi), false);
    let f_pill = Font::new(sf(11, dpi), false);
    let radius = s(14, dpi) as f32;
    g.fill_round(card, radius, theme::CARD);

    // Вкладки-пилюли с переносом.
    let mut tx = card.x + p;
    let mut ty = card.y + p;
    let tab_limit = card.right() - p;
    for (i, label) in widgets::SOUND_TABS.iter().enumerate() {
        let tw = g.measure_text(label, &f_tab).0.ceil() as i32 + s(18, dpi);
        if tx + tw > tab_limit && tx > card.x + p {
            tx = card.x + p;
            ty += tab_h + gap_y;
        }
        let r = Rect::new(tx, ty, tw, tab_h);
        let hit = Hit::SoundTab(i as u8);
        let amt = app.hover_amt(&hit);
        let active = app.sound_tab.index() == i;
        let bg = if active {
            theme::ACCENT
        } else {
            theme::mix(theme::PANEL, theme::CARD_HOVER, amt)
        };
        let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
        g.fill_round(r, tab_h as f32 / 2.0, bg);
        g.text(label, &f_tab, r, fg, TextFlags::CENTER | TextFlags::VCENTER);
        push_hit(&mut app.hits, r, area, hit);
        tx += tw + gap_x;
    }
    let mut y = ty + tab_h + s(8, dpi);

    if app.sound_tab == SoundTab::Overview {
        paint_overview(app, g, card, y, dpi, area);
    } else {
        let row_h = s(42, dpi);
        let controls = tab_controls(app.sound_tab);
        for ctl in controls {
            let row = Rect::new(card.x, y, card.w, row_h);
            match ctl {
                Ctl::Toggle(id, label) => {
                    let on = fx_bool_get(&fx, id).unwrap_or(false);
                    draw_toggle(app, g, card, row, id, label, on, dpi, area, &f_body);
                }
                Ctl::Slider(id) => {
                    let v = fx_get(&fx, id);
                    draw_slider(app, g, card, row, id, v, dpi, area, &f_body);
                }
                Ctl::Choice(group, label, labels) => {
                    let sel = choice_index(&fx, group);
                    draw_choice(
                        app, g, card, row, group, label, labels, sel, dpi, area, &f_body,
                        &f_pill,
                    );
                }
            }
            y += row_h;
        }
    }
    let _ = y;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_value_hits_edges_and_step() {
        let m = param_meta(30).unwrap();
        let tr = Rect::new(100, 0, 200, 20);
        assert_eq!(slider_value(tr, 100, &m), 0.0);
        assert_eq!(slider_value(tr, 300, &m), 18.0);
        assert_eq!(slider_value(tr, 200, &m), 9.0);
        assert_eq!(slider_value(tr, 185, &m), 7.5);
        assert_eq!(slider_value(tr, 0, &m), 0.0);
        assert_eq!(slider_value(tr, 999, &m), 18.0);
    }

    #[test]
    fn slider_value_uses_fractional_steps() {
        let m = param_meta(62).unwrap(); // 0..1.5 шаг 0.05
        let tr = Rect::new(0, 0, 100, 10);
        assert!((slider_value(tr, 100, &m) - 1.5).abs() < 1e-5);
        assert!((slider_value(tr, 50, &m) - 0.75).abs() < 1e-5);
        let v = slider_value(tr, 33, &m);
        assert!((v * 20.0 - (v * 20.0).round()).abs() < 1e-4, "{v}");
    }

    #[test]
    fn fx_set_clamps_and_rounds() {
        let mut fx = FxSettings::default();
        assert!(fx_set(&mut fx, 10, 99.0));
        assert_eq!(fx.eq_gains[0], 12.0);
        assert!(fx_set(&mut fx, 10, -99.0));
        assert_eq!(fx.eq_gains[0], -12.0);
        assert!(fx_set(&mut fx, 86, 0.0));
        assert_eq!(fx.rev_decay_s, 0.2);
        assert!(fx_set(&mut fx, 86, 99.0));
        assert_eq!(fx.rev_decay_s,8.0);
        assert!(fx_set(&mut fx, 62, 0.123));
        assert!((fx.cf_delay_ms - 0.1).abs() < 1e-5);
        assert!(!fx_set(&mut fx, 999, 1.0));
    }

    #[test]
    fn toggles_and_choices_work() {
        let mut fx = FxSettings::default();
        assert_eq!(fx_toggle(&mut fx, 200), Some(false));
        assert!(!fx.enabled);
        assert_eq!(fx_toggle(&mut fx, 201), Some(true));
        assert!(fx.eq_enabled);
        assert!(apply_choice(&mut fx, 2, 0));
        assert_eq!(fx.cf_preset, "chu");
        assert_eq!(fx.cf_fc_hz, 700.0);
        assert_eq!(fx.cf_level_db, 6.0);
        assert_eq!(fx.cf_delay_ms, 0.4);
        assert!(apply_choice(&mut fx, 2, 1));
        assert_eq!(fx.cf_preset, "meier");
        assert_eq!(fx.cf_fc_hz, 650.0);
        assert_eq!(fx.cf_level_db, 9.5);
        assert_eq!(fx.cf_delay_ms, 0.3);
        assert!(apply_choice(&mut fx, 3, 2));
        assert_eq!(fx.rev_preset, "hall");
        assert_eq!(fx.rev_room_size, 400.0);
        assert_eq!(fx.rev_field, 18.0);
        assert_eq!(fx.rev_damping, 40.0);
        assert_eq!(fx.rev_decay_s, 2.4);
        assert_eq!(fx.rev_predelay_ms, 35.0);
        assert!(apply_choice(&mut fx, 1, 2));
        assert_eq!(fx.bb_mode, "sub");
        assert!(apply_choice(&mut fx, 4, 1));
        assert_eq!(fx.sur_mode, "differential");
        assert!(!apply_choice(&mut fx, 9, 0));
        assert_eq!(choice_index(&fx, 1), 2);
        assert_eq!(choice_index(&fx, 3), 2);
    }

    #[test]
    fn value_formats_match_ranges() {
        assert_eq!(fmt_value(10, 3.0), "+3.0 дБ");
        assert_eq!(fmt_value(30, 6.0), "+6.0 дБ");
        assert_eq!(fmt_value(80, 400.0), "400 м³");
        assert_eq!(fmt_value(86, 2.4), "2.4 с");
        assert_eq!(fmt_value(101, 2.5), "2.5:1");
        assert_eq!(fmt_value(62, 0.4), "0.40 мс");
    }
}
