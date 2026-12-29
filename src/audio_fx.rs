//! Собственный звуковой тракт: эквалайзер, тембр, бас-буст, ясность,
//! стерео, задержки, crossfeed, реверберация, окружение, динамика и лимитер.
//! Чистый Rust без WinAPI — движок тестируется юнит-тестами.

use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Настройки и пресеты
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct FxSettings {
    pub enabled: bool,
    pub preset: String,
    pub eq_enabled: bool,
    pub eq_gains: [f32; 10],
    pub preamp_db: f32,
    pub auto_preamp: bool,
    pub bass_enabled: bool,
    pub bass_gain_db: f32,
    pub bass_freq_hz: f32,
    pub treble_enabled: bool,
    pub treble_gain_db: f32,
    pub treble_freq_hz: f32,
    pub bb_enabled: bool,
    pub bb_mode: String,
    pub bb_gain_db: f32,
    pub bb_freq_hz: f32,
    pub bb_q: f32,
    pub bb_mix_pct: f32,
    pub clarity_enabled: bool,
    pub clarity_gain_db: f32,
    pub clarity_freq_hz: f32,
    pub width_enabled: bool,
    pub width_pct: f32,
    pub bass_mono_enabled: bool,
    pub bass_mono_hz: f32,
    pub delay_enabled: bool,
    pub delay_left_ms: f32,
    pub delay_right_ms: f32,
    pub cf_enabled: bool,
    pub cf_preset: String,
    pub cf_fc_hz: f32,
    pub cf_level_db: f32,
    pub cf_delay_ms: f32,
    pub cf_dry_pct: f32,
    pub rev_enabled: bool,
    pub rev_preset: String,
    pub rev_room_size: f32,
    pub rev_field: f32,
    pub rev_damping: f32,
    pub rev_decay_s: f32,
    pub rev_predelay_ms: f32,
    pub rev_wet_pct: f32,
    pub rev_dry_pct: f32,
    pub sur_enabled: bool,
    pub sur_mode: String,
    pub sur_strength: f32,
    pub sur_delay_ms: f32,
    pub comp_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_knee_db: f32,
    pub comp_makeup_db: f32,
    pub boost_enabled: bool,
    pub boost_strength: f32,
    pub lim_enabled: bool,
    pub lim_threshold_db: f32,
    pub lim_release_ms: f32,
    pub out_gain_db: f32,
}

pub const EQ_FREQS: [f32; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// (id, русское название) — порядок используется пилюлями в настройках.
pub const PRESETS: &[(&str, &str)] = &[
    ("flat", "Плоский"),
    ("bass", "Бас"),
    ("vshape", "Бас и высокие"),
    ("rock", "Рок"),
    ("pop", "Поп"),
    ("jazz", "Джаз"),
    ("classical", "Классика"),
    ("electronic", "Электроника"),
    ("vocal", "Вокал"),
    ("podcast", "Подкаст"),
    ("night", "Ночной"),
    ("hall", "Концертный зал"),
    ("club", "Клуб"),
    ("headphones", "Наушники 3D"),
    ("user", "Пользовательский"),
];

pub const REV_PRESETS: &[(&str, &str)] = &[
    ("room", "Комната"),
    ("bathroom", "Ванная"),
    ("hall", "Зал"),
    ("auditorium", "Аудитория"),
    ("stadium", "Стадион"),
    ("cave", "Пещера"),
    ("cathedral", "Собор"),
    ("custom", "Свой"),
];

pub const CF_PRESETS: &[(&str, &str)] = &[
    ("chu", "Chu Moy"),
    ("meier", "Jan Meier"),
    ("custom", "Свой"),
];

pub const BB_MODES: &[(&str, &str)] = &[("shelf", "Шелф"), ("peak", "Пик"), ("sub", "Сабвуфер")];
pub const SUR_MODES: &[(&str, &str)] = &[
    ("wide", "Широкое стерео"),
    ("differential", "Дифференциальное"),
    ("field", "Полевое"),
];

fn clamp_step(v: f32, min: f32, max: f32, step: f32) -> f32 {
    if !v.is_finite() {
        return min;
    }
    let n = ((v - min) / step).round();
    let q = (min + n * step).clamp(min, max);
    // Округление до 4 знаков делает шаги 0.05/0.1 идемпотентными при JSON-roundtrip
    // (23 * 0.1f32 = 2.3000002 → 2.3).
    ((q * 10000.0).round() / 10000.0).clamp(min, max)
}

impl Default for FxSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            preset: "flat".into(),
            eq_enabled: false,
            eq_gains: [0.0; 10],
            preamp_db: 0.0,
            auto_preamp: true,
            bass_enabled: false,
            bass_gain_db: 0.0,
            bass_freq_hz: 105.0,
            treble_enabled: false,
            treble_gain_db: 0.0,
            treble_freq_hz: 8000.0,
            bb_enabled: false,
            bb_mode: "shelf".into(),
            bb_gain_db: 6.0,
            bb_freq_hz: 80.0,
            bb_q: 1.0,
            bb_mix_pct: 100.0,
            clarity_enabled: false,
            clarity_gain_db: 4.0,
            clarity_freq_hz: 3500.0,
            width_enabled: false,
            width_pct: 120.0,
            bass_mono_enabled: false,
            bass_mono_hz: 120.0,
            delay_enabled: false,
            delay_left_ms: 0.0,
            delay_right_ms: 0.0,
            cf_enabled: false,
            cf_preset: "chu".into(),
            cf_fc_hz: 700.0,
            cf_level_db: 6.0,
            cf_delay_ms: 0.4,
            cf_dry_pct: 100.0,
            rev_enabled: false,
            rev_preset: "room".into(),
            rev_room_size: 80.0,
            rev_field: 12.0,
            rev_damping: 50.0,
            rev_decay_s: 1.5,
            rev_predelay_ms: 20.0,
            rev_wet_pct: 20.0,
            rev_dry_pct: 100.0,
            sur_enabled: false,
            sur_mode: "wide".into(),
            sur_strength: 50.0,
            sur_delay_ms: 10.0,
            comp_enabled: false,
            comp_threshold_db: -18.0,
            comp_ratio: 3.0,
            comp_attack_ms: 10.0,
            comp_release_ms: 200.0,
            comp_knee_db: 6.0,
            comp_makeup_db: 0.0,
            boost_enabled: false,
            boost_strength: 50.0,
            lim_enabled: true,
            lim_threshold_db: -0.5,
            lim_release_ms: 80.0,
            out_gain_db: 0.0,
        }
    }
}

pub fn set_rev_preset(f: &mut FxSettings, id: &str) {
    let name = REV_PRESETS
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(k, _)| *k)
        .unwrap_or("room");
    let (size, field, damp, decay, pre) = match name {
        "room" => (80.0, 12.0, 50.0, 1.2, 15.0),
        "bathroom" => (25.0, 6.0, 60.0, 0.9, 8.0),
        "hall" => (400.0, 18.0, 40.0, 2.4, 35.0),
        "auditorium" => (700.0, 20.0, 50.0, 3.0, 45.0),
        "stadium" => (1000.0, 36.0, 30.0, 4.5, 60.0),
        "cave" => (300.0, 24.0, 75.0, 5.0, 40.0),
        "cathedral" => (1000.0, 28.0, 25.0, 6.0, 70.0),
        _ => (f.rev_room_size, f.rev_field, f.rev_damping, f.rev_decay_s, f.rev_predelay_ms),
    };
    f.rev_preset = name.to_string();
    if name != "custom" {
        f.rev_room_size = size;
        f.rev_field = field;
        f.rev_damping = damp;
        f.rev_decay_s = decay;
        f.rev_predelay_ms = pre;
    }
}

pub fn set_cf_preset(f: &mut FxSettings, id: &str) {
    let name = CF_PRESETS
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(k, _)| *k)
        .unwrap_or("chu");
    f.cf_preset = name.to_string();
    match name {
        "chu" => {
            f.cf_fc_hz = 700.0;
            f.cf_level_db = 6.0;
            f.cf_delay_ms = 0.4;
        }
        "meier" => {
            f.cf_fc_hz = 650.0;
            f.cf_level_db = 9.5;
            f.cf_delay_ms = 0.3;
        }
        _ => {}
    }
}

impl FxSettings {
    /// Выставляет готовый набор эффектов; мастер-выключатель `enabled` не трогает.
    pub fn apply_preset(&mut self, id: &str) {
        let id = PRESETS.iter().find(|(k, _)| *k == id).map(|(k, _)| *k).unwrap_or("flat");
        let enabled = self.enabled;
        let mut p = FxSettings::default();
        p.enabled = enabled;
        p.preset = id.to_string();
        match id {
            "bass" => {
                p.bb_enabled = true;
                p.bb_mode = "shelf".into();
                p.bb_gain_db = 6.0;
                p.bb_freq_hz = 80.0;
                p.bb_q = 1.0;
                p.bass_enabled = true;
                p.bass_gain_db = 2.0;
                p.bass_freq_hz = 105.0;
            }
            "vshape" => {
                p.eq_enabled = true;
                p.eq_gains = [3.0, 2.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0];
                p.treble_enabled = true;
                p.treble_gain_db = 4.0;
                p.treble_freq_hz = 10000.0;
            }
            "rock" => {
                p.eq_enabled = true;
                p.eq_gains = [-1.0, 1.0, 3.0, 4.0, 2.0, 0.0, -1.0, 1.0, 2.0, 3.0];
            }
            "pop" => {
                p.eq_enabled = true;
                p.eq_gains = [-1.0, 0.0, 2.0, 3.0, 1.0, 0.0, 1.0, 2.0, 2.0, 1.0];
                p.clarity_enabled = true;
                p.clarity_gain_db = 2.0;
                p.clarity_freq_hz = 3500.0;
            }
            "jazz" => {
                p.eq_enabled = true;
                p.eq_gains = [2.0, 2.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 2.0, 2.0];
                p.treble_enabled = true;
                p.treble_gain_db = 2.0;
                p.treble_freq_hz = 8000.0;
            }
            "classical" => {
                p.eq_enabled = true;
                p.eq_gains = [2.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, -1.0, 0.0, 2.0];
                p.rev_enabled = true;
                set_rev_preset(&mut p, "hall");
                p.rev_wet_pct = 15.0;
                p.rev_dry_pct = 95.0;
            }
            "electronic" => {
                p.eq_enabled = true;
                p.eq_gains = [3.0, 2.0, 0.0, -1.0, 0.0, 1.0, 1.0, 2.0, 3.0, 2.0];
                p.bb_enabled = true;
                p.bb_mode = "shelf".into();
                p.bb_gain_db = 5.0;
                p.bb_freq_hz = 70.0;
                p.bb_q = 1.0;
            }
            "vocal" => {
                p.eq_enabled = true;
                p.eq_gains = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 2.0, 1.0, 0.0, -1.0];
                p.clarity_enabled = true;
                p.clarity_gain_db = 3.0;
                p.clarity_freq_hz = 3500.0;
            }
            "podcast" => {
                p.eq_enabled = true;
                p.eq_gains = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 2.0, 1.0, 0.0, -2.0];
                p.clarity_enabled = true;
                p.clarity_gain_db = 4.0;
                p.clarity_freq_hz = 3500.0;
                p.comp_enabled = true;
                p.comp_threshold_db = -20.0;
                p.comp_ratio = 2.5;
                p.comp_makeup_db = 2.0;
            }
            "night" => {
                p.comp_enabled = true;
                p.comp_threshold_db = -30.0;
                p.comp_ratio = 4.0;
                p.boost_enabled = true;
                p.boost_strength = 60.0;
                p.treble_enabled = true;
                p.treble_gain_db = -2.0;
                p.treble_freq_hz = 8000.0;
            }
            "hall" => {
                p.rev_enabled = true;
                set_rev_preset(&mut p, "hall");
                p.rev_wet_pct = 30.0;
                p.rev_dry_pct = 90.0;
            }
            "club" => {
                p.bb_enabled = true;
                p.bb_mode = "shelf".into();
                p.bb_gain_db = 8.0;
                p.bb_freq_hz = 70.0;
                p.bass_enabled = true;
                p.bass_gain_db = 3.0;
                p.rev_enabled = true;
                p.rev_preset = "club".into();
                p.rev_room_size = 120.0;
                p.rev_field = 12.0;
                p.rev_damping = 50.0;
                p.rev_decay_s = 1.1;
                p.rev_predelay_ms = 15.0;
                p.rev_wet_pct = 15.0;
                p.rev_dry_pct = 100.0;
            }
            "headphones" => {
                p.bb_enabled = true;
                p.bb_mode = "shelf".into();
                p.bb_gain_db = 3.0;
                p.bb_freq_hz = 80.0;
                p.cf_enabled = true;
                set_cf_preset(&mut p, "chu");
                p.sur_enabled = true;
                p.sur_mode = "wide".into();
                p.sur_strength = 35.0;
            }
            _ => {}
        }
        *self = p;
    }
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

pub fn fx_to_json(f: &FxSettings) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("enabled".to_string(), json!(f.enabled));
    m.insert("preset".to_string(), json!(f.preset));
    m.insert("eq_enabled".to_string(), json!(f.eq_enabled));
    m.insert("eq_gains".to_string(), json!(f.eq_gains));
    m.insert("preamp_db".to_string(), json!(f.preamp_db));
    m.insert("auto_preamp".to_string(), json!(f.auto_preamp));
    m.insert("bass_enabled".to_string(), json!(f.bass_enabled));
    m.insert("bass_gain_db".to_string(), json!(f.bass_gain_db));
    m.insert("bass_freq_hz".to_string(), json!(f.bass_freq_hz));
    m.insert("treble_enabled".to_string(), json!(f.treble_enabled));
    m.insert("treble_gain_db".to_string(), json!(f.treble_gain_db));
    m.insert("treble_freq_hz".to_string(), json!(f.treble_freq_hz));
    m.insert("bb_enabled".to_string(), json!(f.bb_enabled));
    m.insert("bb_mode".to_string(), json!(f.bb_mode));
    m.insert("bb_gain_db".to_string(), json!(f.bb_gain_db));
    m.insert("bb_freq_hz".to_string(), json!(f.bb_freq_hz));
    m.insert("bb_q".to_string(), json!(f.bb_q));
    m.insert("bb_mix_pct".to_string(), json!(f.bb_mix_pct));
    m.insert("clarity_enabled".to_string(), json!(f.clarity_enabled));
    m.insert("clarity_gain_db".to_string(), json!(f.clarity_gain_db));
    m.insert("clarity_freq_hz".to_string(), json!(f.clarity_freq_hz));
    m.insert("width_enabled".to_string(), json!(f.width_enabled));
    m.insert("width_pct".to_string(), json!(f.width_pct));
    m.insert("bass_mono_enabled".to_string(), json!(f.bass_mono_enabled));
    m.insert("bass_mono_hz".to_string(), json!(f.bass_mono_hz));
    m.insert("delay_enabled".to_string(), json!(f.delay_enabled));
    m.insert("delay_left_ms".to_string(), json!(f.delay_left_ms));
    m.insert("delay_right_ms".to_string(), json!(f.delay_right_ms));
    m.insert("cf_enabled".to_string(), json!(f.cf_enabled));
    m.insert("cf_preset".to_string(), json!(f.cf_preset));
    m.insert("cf_fc_hz".to_string(), json!(f.cf_fc_hz));
    m.insert("cf_level_db".to_string(), json!(f.cf_level_db));
    m.insert("cf_delay_ms".to_string(), json!(f.cf_delay_ms));
    m.insert("cf_dry_pct".to_string(), json!(f.cf_dry_pct));
    m.insert("rev_enabled".to_string(), json!(f.rev_enabled));
    m.insert("rev_preset".to_string(), json!(f.rev_preset));
    m.insert("rev_room_size".to_string(), json!(f.rev_room_size));
    m.insert("rev_field".to_string(), json!(f.rev_field));
    m.insert("rev_damping".to_string(), json!(f.rev_damping));
    m.insert("rev_decay_s".to_string(), json!(f.rev_decay_s));
    m.insert("rev_predelay_ms".to_string(), json!(f.rev_predelay_ms));
    m.insert("rev_wet_pct".to_string(), json!(f.rev_wet_pct));
    m.insert("rev_dry_pct".to_string(), json!(f.rev_dry_pct));
    m.insert("sur_enabled".to_string(), json!(f.sur_enabled));
    m.insert("sur_mode".to_string(), json!(f.sur_mode));
    m.insert("sur_strength".to_string(), json!(f.sur_strength));
    m.insert("sur_delay_ms".to_string(), json!(f.sur_delay_ms));
    m.insert("comp_enabled".to_string(), json!(f.comp_enabled));
    m.insert("comp_threshold_db".to_string(), json!(f.comp_threshold_db));
    m.insert("comp_ratio".to_string(), json!(f.comp_ratio));
    m.insert("comp_attack_ms".to_string(), json!(f.comp_attack_ms));
    m.insert("comp_release_ms".to_string(), json!(f.comp_release_ms));
    m.insert("comp_knee_db".to_string(), json!(f.comp_knee_db));
    m.insert("comp_makeup_db".to_string(), json!(f.comp_makeup_db));
    m.insert("boost_enabled".to_string(), json!(f.boost_enabled));
    m.insert("boost_strength".to_string(), json!(f.boost_strength));
    m.insert("lim_enabled".to_string(), json!(f.lim_enabled));
    m.insert("lim_threshold_db".to_string(), json!(f.lim_threshold_db));
    m.insert("lim_release_ms".to_string(), json!(f.lim_release_ms));
    m.insert("out_gain_db".to_string(), json!(f.out_gain_db));
    Value::Object(m)
}

fn num(o: &Value, key: &str) -> Option<f32> {
    o.get(key).and_then(|v| v.as_f64()).map(|x| x as f32)
}
fn bool_at(o: &Value, key: &str) -> Option<bool> {
    o.get(key).and_then(|v| v.as_bool())
}
fn white(o: &Value, key: &str, allowed: &[&str], default: &str) -> String {
    match o.get(key).and_then(|v| v.as_str()) {
        Some(s) if allowed.contains(&s) => s.to_string(),
        _ => default.to_string(),
    }
}

pub fn fx_from_json(v: Option<&Value>) -> FxSettings {
    let mut f = FxSettings::default();
    let Some(o) = v.filter(|x| x.is_object()) else {
        return f;
    };
    if let Some(x) = bool_at(o, "enabled") { f.enabled = x; }
    let ids: Vec<&str> = PRESETS.iter().map(|(k, _)| *k).collect();
    f.preset = white(o, "preset", &ids, &f.preset);
    if let Some(x) = bool_at(o, "eq_enabled") { f.eq_enabled = x; }
    if let Some(arr) = o.get("eq_gains").and_then(|x| x.as_array()) {
        for i in 0..10 {
            if let Some(x) = arr.get(i).and_then(|x| x.as_f64()) {
                f.eq_gains[i] = clamp_step(x as f32, -12.0, 12.0, 0.5);
            }
        }
    }
    if let Some(x) = num(o, "preamp_db") { f.preamp_db = clamp_step(x, -12.0, 12.0, 0.5); }
    if let Some(x) = bool_at(o, "auto_preamp") { f.auto_preamp = x; }
    if let Some(x) = bool_at(o, "bass_enabled") { f.bass_enabled = x; }
    if let Some(x) = num(o, "bass_gain_db") { f.bass_gain_db = clamp_step(x, -15.0, 15.0, 0.5); }
    if let Some(x) = num(o, "bass_freq_hz") { f.bass_freq_hz = clamp_step(x, 40.0, 200.0, 5.0); }
    if let Some(x) = bool_at(o, "treble_enabled") { f.treble_enabled = x; }
    if let Some(x) = num(o, "treble_gain_db") { f.treble_gain_db = clamp_step(x, -15.0, 15.0, 0.5); }
    if let Some(x) = num(o, "treble_freq_hz") { f.treble_freq_hz = clamp_step(x, 4000.0, 16000.0, 500.0); }
    if let Some(x) = bool_at(o, "bb_enabled") { f.bb_enabled = x; }
    let modes: Vec<&str> = BB_MODES.iter().map(|(k, _)| *k).collect();
    f.bb_mode = white(o, "bb_mode", &modes, &f.bb_mode);
    if let Some(x) = num(o, "bb_gain_db") { f.bb_gain_db = clamp_step(x, 0.0, 18.0, 0.5); }
    if let Some(x) = num(o, "bb_freq_hz") { f.bb_freq_hz = clamp_step(x, 40.0, 160.0, 5.0); }
    if let Some(x) = num(o, "bb_q") { f.bb_q = clamp_step(x, 0.5, 3.0, 0.1); }
    if let Some(x) = num(o, "bb_mix_pct") { f.bb_mix_pct = clamp_step(x, 0.0, 100.0, 5.0); }
    if let Some(x) = bool_at(o, "clarity_enabled") { f.clarity_enabled = x; }
    if let Some(x) = num(o, "clarity_gain_db") { f.clarity_gain_db = clamp_step(x, 0.0, 12.0, 0.5); }
    if let Some(x) = num(o, "clarity_freq_hz") { f.clarity_freq_hz = clamp_step(x, 1500.0, 8000.0, 250.0); }
    if let Some(x) = bool_at(o, "width_enabled") { f.width_enabled = x; }
    if let Some(x) = num(o, "width_pct") { f.width_pct = clamp_step(x, 0.0, 200.0, 5.0); }
    if let Some(x) = bool_at(o, "bass_mono_enabled") { f.bass_mono_enabled = x; }
    if let Some(x) = num(o, "bass_mono_hz") { f.bass_mono_hz = clamp_step(x, 60.0, 300.0, 10.0); }
    if let Some(x) = bool_at(o, "delay_enabled") { f.delay_enabled = x; }
    if let Some(x) = num(o, "delay_left_ms") { f.delay_left_ms = clamp_step(x, 0.0, 20.0, 0.5); }
    if let Some(x) = num(o, "delay_right_ms") { f.delay_right_ms = clamp_step(x, 0.0, 20.0, 0.5); }
    if let Some(x) = bool_at(o, "cf_enabled") { f.cf_enabled = x; }
    let cf: Vec<&str> = CF_PRESETS.iter().map(|(k, _)| *k).collect();
    f.cf_preset = white(o, "cf_preset", &cf, &f.cf_preset);
    if let Some(x) = num(o, "cf_fc_hz") { f.cf_fc_hz = clamp_step(x, 400.0, 1200.0, 25.0); }
    if let Some(x) = num(o, "cf_level_db") { f.cf_level_db = clamp_step(x, 0.0, 15.0, 0.5); }
    if let Some(x) = num(o, "cf_delay_ms") { f.cf_delay_ms = clamp_step(x, 0.0, 1.5, 0.05); }
    if let Some(x) = num(o, "cf_dry_pct") { f.cf_dry_pct = clamp_step(x, 0.0, 100.0, 5.0); }
    if let Some(x) = bool_at(o, "rev_enabled") { f.rev_enabled = x; }
    let rev: Vec<&str> = REV_PRESETS.iter().map(|(k, _)| *k).collect();
    f.rev_preset = white(o, "rev_preset", &rev, &f.rev_preset);
    if let Some(x) = num(o, "rev_room_size") { f.rev_room_size = clamp_step(x, 10.0, 1000.0, 5.0); }
    if let Some(x) = num(o, "rev_field") { f.rev_field = clamp_step(x, 5.0, 36.0, 1.0); }
    if let Some(x) = num(o, "rev_damping") { f.rev_damping = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = num(o, "rev_decay_s") { f.rev_decay_s = clamp_step(x, 0.2, 8.0, 0.1); }
    if let Some(x) = num(o, "rev_predelay_ms") { f.rev_predelay_ms = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = num(o, "rev_wet_pct") { f.rev_wet_pct = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = num(o, "rev_dry_pct") { f.rev_dry_pct = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = bool_at(o, "sur_enabled") { f.sur_enabled = x; }
    let sur: Vec<&str> = SUR_MODES.iter().map(|(k, _)| *k).collect();
    f.sur_mode = white(o, "sur_mode", &sur, &f.sur_mode);
    if let Some(x) = num(o, "sur_strength") { f.sur_strength = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = num(o, "sur_delay_ms") { f.sur_delay_ms = clamp_step(x, 0.0, 30.0, 1.0); }
    if let Some(x) = bool_at(o, "comp_enabled") { f.comp_enabled = x; }
    if let Some(x) = num(o, "comp_threshold_db") { f.comp_threshold_db = clamp_step(x, -40.0, 0.0, 1.0); }
    if let Some(x) = num(o, "comp_ratio") { f.comp_ratio = clamp_step(x, 1.0, 10.0, 0.5); }
    if let Some(x) = num(o, "comp_attack_ms") { f.comp_attack_ms = clamp_step(x, 1.0, 100.0, 1.0); }
    if let Some(x) = num(o, "comp_release_ms") { f.comp_release_ms = clamp_step(x, 20.0, 1000.0, 10.0); }
    if let Some(x) = num(o, "comp_knee_db") { f.comp_knee_db = clamp_step(x, 0.0, 12.0, 1.0); }
    if let Some(x) = num(o, "comp_makeup_db") { f.comp_makeup_db = clamp_step(x, 0.0, 18.0, 0.5); }
    if let Some(x) = bool_at(o, "boost_enabled") { f.boost_enabled = x; }
    if let Some(x) = num(o, "boost_strength") { f.boost_strength = clamp_step(x, 0.0, 100.0, 1.0); }
    if let Some(x) = bool_at(o, "lim_enabled") { f.lim_enabled = x; }
    if let Some(x) = num(o, "lim_threshold_db") { f.lim_threshold_db = clamp_step(x, -6.0, 0.0, 0.5); }
    if let Some(x) = num(o, "lim_release_ms") { f.lim_release_ms = clamp_step(x, 20.0, 500.0, 5.0); }
    if let Some(x) = num(o, "out_gain_db") { f.out_gain_db = clamp_step(x, -12.0, 12.0, 0.5); }
    f
}

/// Проверяет, что настройки не включили ни одного эффекта (для пресета «flat»).
pub fn is_flat(f: &FxSettings) -> bool {
    !f.eq_enabled
        && f.eq_gains.iter().all(|&x| x == 0.0)
        && f.preamp_db == 0.0
        && !f.bass_enabled
        && !f.treble_enabled
        && !f.bb_enabled
        && !f.clarity_enabled
        && !f.width_enabled
        && !f.bass_mono_enabled
        && !f.delay_enabled
        && !f.cf_enabled
        && !f.rev_enabled
        && !f.sur_enabled
        && !f.comp_enabled
        && !f.boost_enabled
        && f.out_gain_db == 0.0
}

// ---------------------------------------------------------------------------
// Примитивы фильтров
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
pub struct BiquadCoef {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

#[derive(Clone, Copy, Default)]
pub struct BiquadState {
    pub z1: f32,
    pub z2: f32,
}

#[inline]
pub fn biquad_process(c: &BiquadCoef, s: &mut BiquadState, x: f32) -> f32 {
    let y = c.b0 * x + s.z1;
    s.z1 = c.b1 * x - c.a1 * y + s.z2;
    s.z2 = c.b2 * x - c.a2 * y;
    y
}

fn norm(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> BiquadCoef {
    if a0.abs() < 1e-12 {
        return BiquadCoef { b0: 1.0, ..Default::default() };
    }
    BiquadCoef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
}

fn peaking(fs: f32, f: f32, q: f32, db: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let a = 10f32.powf(db / 40.0);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01));
    norm(
        1.0 + alpha * a,
        -2.0 * cs,
        1.0 - alpha * a,
        1.0 + alpha / a,
        -2.0 * cs,
        1.0 - alpha / a,
    )
}

fn low_shelf(fs: f32, f: f32, db: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let a = 10f32.powf(db / 40.0);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / std::f32::consts::SQRT_2;
    let sa = a.sqrt();
    let two_sa_al = 2.0 * sa * alpha;
    norm(
        a * ((a + 1.0) - (a - 1.0) * cs + two_sa_al),
        2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
        a * ((a + 1.0) - (a - 1.0) * cs - two_sa_al),
        (a + 1.0) + (a - 1.0) * cs + two_sa_al,
        -2.0 * ((a - 1.0) + (a + 1.0) * cs),
        (a + 1.0) + (a - 1.0) * cs - two_sa_al,
    )
}

fn high_shelf(fs: f32, f: f32, db: f32, q: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let a = 10f32.powf(db / 40.0);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01));
    let sa = a.sqrt();
    let two_sa_al = 2.0 * sa * alpha;
    norm(
        a * ((a + 1.0) + (a - 1.0) * cs + two_sa_al),
        -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
        a * ((a + 1.0) + (a - 1.0) * cs - two_sa_al),
        (a + 1.0) - (a - 1.0) * cs + two_sa_al,
        2.0 * ((a - 1.0) - (a + 1.0) * cs),
        (a + 1.0) - (a - 1.0) * cs - two_sa_al,
    )
}

fn lpf(fs: f32, f: f32, q: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01));
    let b0 = (1.0 - cs) * 0.5;
    norm(b0, 1.0 - cs, b0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

fn hpf(fs: f32, f: f32, q: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01));
    let b0 = (1.0 + cs) * 0.5;
    norm(b0, -(1.0 + cs), b0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

#[allow(dead_code)]
fn allpass(fs: f32, f: f32, q: f32) -> BiquadCoef {
    let f = f.clamp(10.0, fs * 0.49);
    let w0 = 2.0 * std::f32::consts::PI * f / fs;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01));
    norm(1.0 - alpha, -2.0 * cs, 1.0 + alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

#[derive(Clone, Copy, Default)]
struct Lpf1 {
    y: f32,
}

impl Lpf1 {
    fn reset(&mut self) {
        self.y = 0.0;
    }
    #[inline]
    fn process(&mut self, x: f32, k: f32) -> f32 {
        self.y = (1.0 - k) * x + k * self.y;
        self.y
    }
}

// ---------------------------------------------------------------------------
// Линии задержки
// ---------------------------------------------------------------------------

struct DelayLine {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
}

impl DelayLine {
    fn new(cap: usize) -> Self {
        let cap = cap.max(2);
        Self { buf: vec![0.0; cap], pos: 0, len: 0 }
    }
    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
    #[inline]
    fn set_ms(&mut self, ms: f32, fs: f32) {
        let max = self.buf.len() - 1;
        self.len = ((ms.max(0.0) * 0.001 * fs).round() as usize).min(max);
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        if self.len == 0 {
            // При нулевой задержке сигнал проходит без изменений, но остаётся
            // в кольце, чтобы следующие сэмплы читали историю после смены длины.
            let cap = self.buf.len();
            self.buf[self.pos] = x;
            self.pos = (self.pos + 1) % cap;
            return x;
        }
        let cap = self.buf.len();
        let idx = (self.pos + cap - (self.len % cap)) % cap;
        let out = self.buf[idx];
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % cap;
        out
    }
}

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
    filter: f32,
    feedback: f32,
    damp: f32,
}

impl Comb {
    fn new(cap: usize) -> Self {
        let cap = cap.max(2);
        Self { buf: vec![0.0; cap], pos: 0, len: 0, filter: 0.0, feedback: 0.0, damp: 0.0 }
    }
    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
        self.filter = 0.0;
    }
    #[inline]
    fn set(&mut self, len: usize, feedback: f32, damp: f32) {
        self.len = len.min(self.buf.len() - 1);
        self.feedback = feedback;
        self.damp = damp;
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let cap = self.buf.len();
        let idx = if self.len == 0 { self.pos } else { (self.pos + cap - (self.len % cap)) % cap };
        let out = self.buf[idx];
        self.filter = out * (1.0 - self.damp) + self.filter * self.damp;
        self.buf[self.pos] = x + self.filter * self.feedback;
        self.pos = (self.pos + 1) % cap;
        out
    }
}

struct AllpassLine {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
    g: f32,
}

impl AllpassLine {
    fn new(cap: usize) -> Self {
        let cap = cap.max(2);
        Self { buf: vec![0.0; cap], pos: 0, len: 0, g: 0.5 }
    }
    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
    #[inline]
    fn set(&mut self, len: usize, g: f32) {
        self.len = len.min(self.buf.len() - 1);
        self.g = g;
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let cap = self.buf.len();
        let idx = if self.len == 0 { self.pos } else { (self.pos + cap - (self.len % cap)) % cap };
        let bufout = self.buf[idx];
        let y = bufout - self.g * x;
        self.buf[self.pos] = x + self.g * y;
        self.pos = (self.pos + 1) % cap;
        y
    }
}

struct ReverbChannel {
    combs: [Comb; 4],
    allpass: [AllpassLine; 2],
}

impl ReverbChannel {
    fn new(fs: f32) -> Self {
        // Максимальная длина гребёнки при room=1000, field=36:
        // 43.7 мс * sqrt(1000/80) * 1.6 ≈ 247 мс (+0.7 мс правому каналу).
        let comb_cap = |ms: f32| -> usize { ((ms * 3.85 + 4.0) * fs / 1000.0) as usize + 8 };
        let ap_cap = |ms: f32| -> usize { ((ms * 3.6 + 4.0) * fs / 1000.0) as usize + 8 };
        Self {
            combs: [
                Comb::new(comb_cap(29.7)),
                Comb::new(comb_cap(37.1)),
                Comb::new(comb_cap(41.1)),
                Comb::new(comb_cap(43.7)),
            ],
            allpass: [AllpassLine::new(ap_cap(5.0)), AllpassLine::new(ap_cap(1.7))],
        }
    }
    fn reset(&mut self) {
        for c in self.combs.iter_mut() {
            c.reset();
        }
        for a in self.allpass.iter_mut() {
            a.reset();
        }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let mut sum = 0.0;
        for c in self.combs.iter_mut() {
            sum += c.process(x);
        }
        let mut y = sum * 0.25;
        for a in self.allpass.iter_mut() {
            y = a.process(y);
        }
        y
    }
}

// ---------------------------------------------------------------------------
// Целевые и сглаженные параметры
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Targets {
    enabled: bool,
    eq_enabled: bool,
    eq_gains: [f32; 10],
    preamp_db: f32,
    auto_preamp: bool,
    bass_enabled: bool,
    bass_gain_db: f32,
    bass_freq_hz: f32,
    treble_enabled: bool,
    treble_gain_db: f32,
    treble_freq_hz: f32,
    bb_enabled: bool,
    bb_mode: u8,
    bb_gain_db: f32,
    bb_freq_hz: f32,
    bb_q: f32,
    bb_mix_pct: f32,
    clarity_enabled: bool,
    clarity_gain_db: f32,
    clarity_freq_hz: f32,
    width_enabled: bool,
    width_pct: f32,
    bass_mono_enabled: bool,
    bass_mono_hz: f32,
    delay_enabled: bool,
    delay_left_ms: f32,
    delay_right_ms: f32,
    cf_enabled: bool,
    cf_fc_hz: f32,
    cf_level_db: f32,
    cf_delay_ms: f32,
    cf_dry_pct: f32,
    rev_enabled: bool,
    rev_room_size: f32,
    rev_field: f32,
    rev_damping: f32,
    rev_decay_s: f32,
    rev_predelay_ms: f32,
    rev_wet_pct: f32,
    rev_dry_pct: f32,
    sur_enabled: bool,
    sur_mode: u8,
    sur_strength: f32,
    sur_delay_ms: f32,
    comp_enabled: bool,
    comp_threshold_db: f32,
    comp_ratio: f32,
    comp_attack_ms: f32,
    comp_release_ms: f32,
    comp_knee_db: f32,
    comp_makeup_db: f32,
    boost_enabled: bool,
    boost_strength: f32,
    lim_enabled: bool,
    lim_threshold_db: f32,
    lim_release_ms: f32,
    out_gain_db: f32,
}

fn mode_index(list: &[(&str, &str)], s: &str) -> u8 {
    list.iter().position(|(k, _)| *k == s).unwrap_or(0) as u8
}

impl Targets {
    fn from_settings(f: &FxSettings) -> Self {
        Self {
            enabled: f.enabled,
            eq_enabled: f.eq_enabled,
            eq_gains: f.eq_gains,
            preamp_db: f.preamp_db,
            auto_preamp: f.auto_preamp,
            bass_enabled: f.bass_enabled,
            bass_gain_db: f.bass_gain_db,
            bass_freq_hz: f.bass_freq_hz,
            treble_enabled: f.treble_enabled,
            treble_gain_db: f.treble_gain_db,
            treble_freq_hz: f.treble_freq_hz,
            bb_enabled: f.bb_enabled,
            bb_mode: mode_index(BB_MODES, &f.bb_mode),
            bb_gain_db: f.bb_gain_db,
            bb_freq_hz: f.bb_freq_hz,
            bb_q: f.bb_q,
            bb_mix_pct: f.bb_mix_pct,
            clarity_enabled: f.clarity_enabled,
            clarity_gain_db: f.clarity_gain_db,
            clarity_freq_hz: f.clarity_freq_hz,
            width_enabled: f.width_enabled,
            width_pct: f.width_pct,
            bass_mono_enabled: f.bass_mono_enabled,
            bass_mono_hz: f.bass_mono_hz,
            delay_enabled: f.delay_enabled,
            delay_left_ms: f.delay_left_ms,
            delay_right_ms: f.delay_right_ms,
            cf_enabled: f.cf_enabled,
            cf_fc_hz: f.cf_fc_hz,
            cf_level_db: f.cf_level_db,
            cf_delay_ms: f.cf_delay_ms,
            cf_dry_pct: f.cf_dry_pct,
            rev_enabled: f.rev_enabled,
            rev_room_size: f.rev_room_size,
            rev_field: f.rev_field,
            rev_damping: f.rev_damping,
            rev_decay_s: f.rev_decay_s,
            rev_predelay_ms: f.rev_predelay_ms,
            rev_wet_pct: f.rev_wet_pct,
            rev_dry_pct: f.rev_dry_pct,
            sur_enabled: f.sur_enabled,
            sur_mode: mode_index(SUR_MODES, &f.sur_mode),
            sur_strength: f.sur_strength,
            sur_delay_ms: f.sur_delay_ms,
            comp_enabled: f.comp_enabled,
            comp_threshold_db: f.comp_threshold_db,
            comp_ratio: f.comp_ratio,
            comp_attack_ms: f.comp_attack_ms,
            comp_release_ms: f.comp_release_ms,
            comp_knee_db: f.comp_knee_db,
            comp_makeup_db: f.comp_makeup_db,
            boost_enabled: f.boost_enabled,
            boost_strength: f.boost_strength,
            lim_enabled: f.lim_enabled,
            lim_threshold_db: f.lim_threshold_db,
            lim_release_ms: f.lim_release_ms,
            out_gain_db: f.out_gain_db,
        }
    }
}

impl Default for Targets {
    fn default() -> Self {
        Self::from_settings(&FxSettings::default())
    }
}

impl Targets {
    #[inline]
    fn lerp_to(&mut self, t: &Targets, k: f32) {
        macro_rules! s {
            ($($f:ident),*) => { $(self.$f += (t.$f - self.$f) * k;)* };
        }
        s!(
            preamp_db, bass_gain_db, bass_freq_hz, treble_gain_db, treble_freq_hz,
            bb_gain_db, bb_freq_hz, bb_q, bb_mix_pct, clarity_gain_db, clarity_freq_hz,
            width_pct, bass_mono_hz, delay_left_ms, delay_right_ms,
            cf_fc_hz, cf_level_db, cf_delay_ms, cf_dry_pct,
            rev_room_size, rev_field, rev_damping, rev_decay_s, rev_predelay_ms, rev_wet_pct, rev_dry_pct,
            sur_strength, sur_delay_ms,
            comp_threshold_db, comp_ratio, comp_attack_ms, comp_release_ms, comp_knee_db, comp_makeup_db,
            boost_strength, lim_threshold_db, lim_release_ms, out_gain_db
        );
        for i in 0..10 {
            self.eq_gains[i] += (t.eq_gains[i] - self.eq_gains[i]) * k;
        }
        // Булевы флаги и режимы переключаются на границе блока.
        self.enabled = t.enabled;
        self.eq_enabled = t.eq_enabled;
        self.auto_preamp = t.auto_preamp;
        self.bass_enabled = t.bass_enabled;
        self.treble_enabled = t.treble_enabled;
        self.bb_enabled = t.bb_enabled;
        self.bb_mode = t.bb_mode;
        self.clarity_enabled = t.clarity_enabled;
        self.width_enabled = t.width_enabled;
        self.bass_mono_enabled = t.bass_mono_enabled;
        self.delay_enabled = t.delay_enabled;
        self.cf_enabled = t.cf_enabled;
        self.rev_enabled = t.rev_enabled;
        self.sur_enabled = t.sur_enabled;
        self.sur_mode = t.sur_mode;
        self.comp_enabled = t.comp_enabled;
        self.boost_enabled = t.boost_enabled;
        self.lim_enabled = t.lim_enabled;
    }
}

// ---------------------------------------------------------------------------
// Движок
// ---------------------------------------------------------------------------

pub struct FxEngine {
    pub fs: f32,
    targets: Targets,
    sm: Targets,
    primed: bool,
    // коэффициенты, пересчитываемые на блоке 32 кадра
    eq_c: [BiquadCoef; 10],
    bass_c: BiquadCoef,
    treble_c: BiquadCoef,
    clarity_c: BiquadCoef,
    bb_c: BiquadCoef,
    sub_c: [BiquadCoef; 2],
    mono_hp_c: [BiquadCoef; 2],
    preamp_g: f32,
    // состояния фильтров
    eq_st: [[BiquadState; 10]; 2],
    bass_st: [BiquadState; 2],
    treble_st: [BiquadState; 2],
    clarity_st: [BiquadState; 2],
    bb_st: [BiquadState; 2],
    sub_st: [BiquadState; 2],
    mono_hp_st: [BiquadState; 2],
    // задержки и surround
    sur_l: DelayLine,
    sur_r: DelayLine,
    sur_s: DelayLine,
    chan_l: DelayLine,
    chan_r: DelayLine,
    // crossfeed
    cf_lp_l: Lpf1,
    cf_lp_r: Lpf1,
    cf_lp_k: f32,
    cf_dl_l: DelayLine,
    cf_dl_r: DelayLine,
    cf_cross: f32,
    cf_dry: f32,
    // реверберация
    rev_pre_l: DelayLine,
    rev_pre_r: DelayLine,
    rev_ch: [ReverbChannel; 2],
    rev_wet: f32,
    rev_dry: f32,
    // динамика
    boost_env: f32,
    boost_gain: f32,
    comp_gr: f32,
    lim_gain: f32,
    out_gain: f32,
    vol_gain: f32,
    vol_target: f32,
    // коэффициенты сглаживания для текущего блока
    boost_att: f32,
    boost_rel: f32,
    boost_smooth: f32,
    comp_att: f32,
    comp_rel: f32,
    lim_rel: f32,
}

impl FxEngine {
    pub fn new(fs: f32) -> Self {
        let fs = if fs.is_finite() && fs > 8000.0 { fs } else { 48000.0 };
        let ms = |ms: f32| -> usize { ((ms * 0.001 * fs).ceil() as usize) + 8 };
        Self {
            fs,
            targets: Targets::default(),
            sm: Targets::default(),
            primed: false,
            eq_c: [BiquadCoef::default(); 10],
            bass_c: BiquadCoef::default(),
            treble_c: BiquadCoef::default(),
            clarity_c: BiquadCoef::default(),
            bb_c: BiquadCoef::default(),
            sub_c: [BiquadCoef::default(); 2],
            mono_hp_c: [BiquadCoef::default(); 2],
            preamp_g: 1.0,
            eq_st: [[BiquadState::default(); 10]; 2],
            bass_st: [BiquadState::default(); 2],
            treble_st: [BiquadState::default(); 2],
            clarity_st: [BiquadState::default(); 2],
            bb_st: [BiquadState::default(); 2],
            sub_st: [BiquadState::default(); 2],
            mono_hp_st: [BiquadState::default(); 2],
            sur_l: DelayLine::new(ms(30.0)),
            sur_r: DelayLine::new(ms(30.0)),
            sur_s: DelayLine::new(ms(30.0)),
            chan_l: DelayLine::new(ms(20.0)),
            chan_r: DelayLine::new(ms(20.0)),
            cf_lp_l: Lpf1::default(),
            cf_lp_r: Lpf1::default(),
            cf_lp_k: 0.0,
            cf_dl_l: DelayLine::new(ms(1.5)),
            cf_dl_r: DelayLine::new(ms(1.5)),
            cf_cross: 0.0,
            cf_dry: 1.0,
            rev_pre_l: DelayLine::new(ms(100.0)),
            rev_pre_r: DelayLine::new(ms(100.0)),
            rev_ch: [ReverbChannel::new(fs), ReverbChannel::new(fs)],
            rev_wet: 0.0,
            rev_dry: 1.0,
            boost_env: 0.0,
            boost_gain: 1.0,
            comp_gr: 0.0,
            lim_gain: 1.0,
            out_gain: 1.0,
            vol_gain: 1.0,
            vol_target: 1.0,
            boost_att: 0.0,
            boost_rel: 0.0,
            boost_smooth: 0.0,
            comp_att: 0.0,
            comp_rel: 0.0,
            lim_rel: 0.0,
        }
    }

    /// Копирует целевые настройки без выделения памяти. Первый вызов после
    /// создания (или после reset) применяет настройки мгновенно, без
    /// переходного процесса от дефолтного пресета; последующие — плавно.
    pub fn set_settings(&mut self, fx: &FxSettings) {
        self.targets = Targets::from_settings(fx);
        if !self.primed {
            self.sm = self.targets;
            self.primed = true;
        }
    }

    pub fn reset(&mut self) {
        self.eq_st = [[BiquadState::default(); 10]; 2];
        self.bass_st = [BiquadState::default(); 2];
        self.treble_st = [BiquadState::default(); 2];
        self.clarity_st = [BiquadState::default(); 2];
        self.bb_st = [BiquadState::default(); 2];
        self.sub_st = [BiquadState::default(); 2];
        self.mono_hp_st = [BiquadState::default(); 2];
        self.sur_l.reset();
        self.sur_r.reset();
        self.sur_s.reset();
        self.chan_l.reset();
        self.chan_r.reset();
        self.cf_lp_l.reset();
        self.cf_lp_r.reset();
        self.cf_dl_l.reset();
        self.cf_dl_r.reset();
        self.rev_pre_l.reset();
        self.rev_pre_r.reset();
        for c in self.rev_ch.iter_mut() {
            c.reset();
        }
        self.boost_env = 0.0;
        self.boost_gain = 1.0;
        self.comp_gr = 0.0;
        self.lim_gain = 1.0;
    }

    fn update_block(&mut self, frames: usize) {
        let block_ms = (frames as f32) * 1000.0 / self.fs;
        let k = 1.0 - (-block_ms / 15.0).exp();
        let t = self.targets;
        self.sm.lerp_to(&t, k);
        let sm = self.sm;
        let fs = self.fs;
        // Предусиление с авто-защитой от перегруза: учитываем только
        // включённые эффекты, иначе дефолтные (выключенные) значения
        // clarity/bb молча приглушали бы весь тракт.
        let eq_pos = if sm.eq_enabled {
            sm.eq_gains.iter().cloned().fold(0.0f32, f32::max)
        } else {
            0.0
        };
        let max_pos = eq_pos
            + if sm.bass_enabled { sm.bass_gain_db.max(0.0) } else { 0.0 }
            + if sm.treble_enabled { sm.treble_gain_db.max(0.0) } else { 0.0 }
            + if sm.clarity_enabled { sm.clarity_gain_db.max(0.0) } else { 0.0 }
            + if sm.bb_enabled { sm.bb_gain_db.max(0.0) } else { 0.0 };
        let pre_db = if sm.auto_preamp && sm.preamp_db == 0.0 {
            -max_pos.max(0.0)
        } else {
            sm.preamp_db
        };
        self.preamp_g = 10f32.powf(pre_db / 20.0);
        for i in 0..10 {
            self.eq_c[i] = peaking(fs, EQ_FREQS[i], 1.41, sm.eq_gains[i]);
        }
        self.bass_c = low_shelf(fs, sm.bass_freq_hz, sm.bass_gain_db);
        self.treble_c = high_shelf(fs, sm.treble_freq_hz, sm.treble_gain_db, std::f32::consts::FRAC_1_SQRT_2);
        self.clarity_c = high_shelf(fs, sm.clarity_freq_hz, sm.clarity_gain_db, 0.7);
        self.bb_c = if sm.bb_mode == 1 {
            peaking(fs, sm.bb_freq_hz, sm.bb_q, sm.bb_gain_db)
        } else {
            low_shelf(fs, sm.bb_freq_hz, sm.bb_gain_db)
        };
        self.sub_c = [lpf(fs, sm.bb_freq_hz, std::f32::consts::FRAC_1_SQRT_2), lpf(fs, sm.bb_freq_hz, std::f32::consts::FRAC_1_SQRT_2)];
        // Два каскада Баттерворта 2-го порядка дают ≥20 дБ подавления
        // на половине частоты среза (60 Гц при срезе 120 Гц).
        let hp = hpf(fs, sm.bass_mono_hz, std::f32::consts::FRAC_1_SQRT_2);
        self.mono_hp_c = [hp, hp];
        // Задержки.
        self.sur_l.set_ms(if sm.sur_mode == 2 { sm.sur_delay_ms } else { 0.0 }, fs);
        self.sur_r.set_ms(if sm.sur_mode == 2 { sm.sur_delay_ms } else { 0.0 }, fs);
        self.sur_s.set_ms(if sm.sur_mode == 1 { sm.sur_delay_ms } else { 0.0 }, fs);
        self.chan_l.set_ms(sm.delay_left_ms, fs);
        self.chan_r.set_ms(sm.delay_right_ms, fs);
        self.cf_lp_k = (-2.0 * std::f32::consts::PI * sm.cf_fc_hz / fs).exp();
        self.cf_dl_l.set_ms(sm.cf_delay_ms, fs);
        self.cf_dl_r.set_ms(sm.cf_delay_ms, fs);
        self.cf_cross = 10f32.powf(-sm.cf_level_db / 20.0);
        self.cf_dry = (sm.cf_dry_pct / 100.0).clamp(0.0, 1.0);
        // Реверберация.
        let room = (sm.rev_room_size.max(10.0) / 80.0).sqrt();
        let field = 0.7 + 0.3 * (sm.rev_field / 12.0);
        let scale = room * field;
        let comb_base = [29.7f32, 37.1, 41.1, 43.7];
        let ap_base = [5.0f32, 1.7];
        let damp = (sm.rev_damping / 100.0 * 0.85).clamp(0.0, 0.95);
        let decay = sm.rev_decay_s.max(0.05);
        for ch in 0..2 {
            for i in 0..4 {
                let ms = comb_base[i] * scale + if ch == 1 { 0.7 } else { 0.0 };
                let len = ((ms * 0.001 * fs).round() as usize).max(1);
                let d_sec = len as f32 / fs;
                let g = 10f32.powf(-3.0 * d_sec / decay).clamp(0.0, 0.999);
                self.rev_ch[ch].combs[i].set(len, g, damp);
            }
            for i in 0..2 {
                let len = ((ap_base[i] * scale * 0.001 * fs).round() as usize).max(1);
                self.rev_ch[ch].allpass[i].set(len, 0.5);
            }
        }
        self.rev_pre_l.set_ms(sm.rev_predelay_ms, fs);
        self.rev_pre_r.set_ms(sm.rev_predelay_ms, fs);
        self.rev_wet = (sm.rev_wet_pct / 100.0).clamp(0.0, 1.0);
        self.rev_dry = (sm.rev_dry_pct / 100.0).clamp(0.0, 1.0);
        // Динамика: коэффициенты сглаживания на кадр.
        let one = |ms: f32| -> f32 { 1.0 - (-1000.0 / (ms.max(0.05) * fs)).exp() };
        self.boost_att = one(5.0);
        self.boost_rel = one(150.0);
        self.boost_smooth = one(10.0);
        self.comp_att = one(sm.comp_attack_ms);
        self.comp_rel = one(sm.comp_release_ms);
        self.lim_rel = one(sm.lim_release_ms);
        self.out_gain = 10f32.powf(sm.out_gain_db / 20.0);
        // Громкость: плавный рамп 15 мс.
        let vk = 1.0 - (-block_ms / 15.0).exp();
        self.vol_gain += (self.vol_target - self.vol_gain) * vk;
    }

    #[inline]
    fn process_frame(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        let sm = self.sm;
        if !sm.enabled {
            return (l * self.vol_gain, r * self.vol_gain);
        }
        l *= self.preamp_g;
        r *= self.preamp_g;
        if sm.eq_enabled {
            for i in 0..10 {
                let c = self.eq_c[i];
                l = biquad_process(&c, &mut self.eq_st[0][i], l);
                r = biquad_process(&c, &mut self.eq_st[1][i], r);
            }
        }
        if sm.bass_enabled {
            let c = self.bass_c;
            l = biquad_process(&c, &mut self.bass_st[0], l);
            r = biquad_process(&c, &mut self.bass_st[1], r);
        }
        if sm.treble_enabled {
            let c = self.treble_c;
            l = biquad_process(&c, &mut self.treble_st[0], l);
            r = biquad_process(&c, &mut self.treble_st[1], r);
        }
        if sm.clarity_enabled {
            let c = self.clarity_c;
            l = biquad_process(&c, &mut self.clarity_st[0], l);
            r = biquad_process(&c, &mut self.clarity_st[1], r);
        }
        // Bass Boost: shelf / peak / суб-бас по моно-сумме.
        if sm.bb_enabled && sm.bb_gain_db > 0.0 {
            if sm.bb_mode == 2 {
                let mut m = (l + r) * 0.5;
                m = biquad_process(&self.sub_c[0], &mut self.sub_st[0], m);
                m = biquad_process(&self.sub_c[1], &mut self.sub_st[1], m);
                let low = m * 10f32.powf(sm.bb_gain_db / 20.0) * (sm.bb_mix_pct / 100.0);
                l += low;
                r += low;
            } else {
                let c = self.bb_c;
                l = biquad_process(&c, &mut self.bb_st[0], l);
                r = biquad_process(&c, &mut self.bb_st[1], r);
            }
        }
        // Ширина стерео и моно-бас.
        if sm.width_enabled || sm.bass_mono_enabled {
            let m = (l + r) * 0.5;
            let mut side = (l - r) * 0.5;
            if sm.width_enabled {
                side *= sm.width_pct / 100.0;
            }
            if sm.bass_mono_enabled {
                let c0 = self.mono_hp_c[0];
                let c1 = self.mono_hp_c[1];
                side = biquad_process(&c0, &mut self.mono_hp_st[0], side);
                side = biquad_process(&c1, &mut self.mono_hp_st[1], side);
            }
            l = m + side;
            r = m - side;
        }
        // Окружение.
        if sm.sur_enabled {
            let k = (sm.sur_strength / 100.0).clamp(0.0, 1.0);
            match sm.sur_mode {
                0 => {
                    let m = (l + r) * 0.5;
                    let side = (l - r) * 0.5 * (1.0 + 1.5 * k);
                    l = m + side;
                    r = m - side;
                }
                1 => {
                    let side = (l - r) * 0.5;
                    let d = self.sur_s.process(side);
                    l -= 0.5 * k * d;
                    r += 0.5 * k * d;
                }
                _ => {
                    let dl = self.sur_l.process(l);
                    let dr = self.sur_r.process(r);
                    let nl = (1.0 - k) * l + 0.6 * k * dr;
                    let nr = (1.0 - k) * r + 0.6 * k * dl;
                    l = nl;
                    r = nr;
                }
            }
        }
        // Независимая задержка каналов (Haas).
        if sm.delay_enabled {
            l = self.chan_l.process(l);
            r = self.chan_r.process(r);
        }
        // Crossfeed для наушников.
        if sm.cf_enabled {
            let low_l = self.cf_lp_l.process(l, self.cf_lp_k);
            let low_r = self.cf_lp_r.process(r, self.cf_lp_k);
            let to_l = self.cf_dl_l.process(low_r);
            let to_r = self.cf_dl_r.process(low_l);
            let nl = self.cf_dry * l + self.cf_cross * to_l;
            let nr = self.cf_dry * r + self.cf_cross * to_r;
            l = nl;
            r = nr;
        }
        // Реверберация Schroeder.
        if sm.rev_enabled {
            let in_l = self.rev_pre_l.process(l);
            let in_r = self.rev_pre_r.process(r);
            let wet_l = self.rev_ch[0].process(in_l) * self.rev_wet;
            let wet_r = self.rev_ch[1].process(in_r) * self.rev_wet;
            l = l * self.rev_dry + wet_l;
            r = r * self.rev_dry + wet_r;
        }
        // Dynamic Boost: подъём тихих мест.
        if sm.boost_enabled {
            let peak = l.abs().max(r.abs());
            let a = if peak > self.boost_env { self.boost_att } else { self.boost_rel };
            self.boost_env += (peak - self.boost_env) * a;
            let level_db = 20.0 * self.boost_env.max(1e-6).log10();
            let deficit = (-30.0 - level_db).clamp(0.0, 30.0);
            let gain_db = ((sm.boost_strength / 100.0) * 0.5 * deficit).min(12.0);
            let target = 10f32.powf(gain_db / 20.0);
            self.boost_gain += (target - self.boost_gain) * self.boost_smooth;
            l *= self.boost_gain;
            r *= self.boost_gain;
        }
        // Компрессор с мягким коленом.
        if sm.comp_enabled {
            let peak = l.abs().max(r.abs());
            let level_db = 20.0 * peak.max(1e-6).log10();
            let thr = sm.comp_threshold_db;
            let knee = sm.comp_knee_db.max(0.0);
            let ratio = sm.comp_ratio.max(1.0);
            let over = if knee <= 0.0 {
                (level_db - thr).max(0.0)
            } else if 2.0 * (level_db - thr) < -knee {
                0.0
            } else if (level_db - thr).abs() * 2.0 <= knee {
                let x = level_db - thr + knee * 0.5;
                (x * x) / (2.0 * knee)
            } else {
                level_db - thr
            };
            let target_gr = if over <= 0.0 { 0.0 } else { -(over - over / ratio) };
            let a = if target_gr < self.comp_gr { self.comp_att } else { self.comp_rel };
            self.comp_gr += (target_gr - self.comp_gr) * a;
            let gain = 10f32.powf((self.comp_gr + sm.comp_makeup_db) / 20.0);
            l *= gain;
            r *= gain;
        }
        // Выходной уровень.
        l *= self.out_gain;
        r *= self.out_gain;
        // Лимитер.
        if sm.lim_enabled {
            let thr = 10f32.powf(sm.lim_threshold_db / 20.0);
            let peak = l.abs().max(r.abs());
            if peak > thr {
                let target = thr / peak;
                if target < self.lim_gain {
                    self.lim_gain = target;
                } else {
                    self.lim_gain += (1.0 - self.lim_gain) * self.lim_rel;
                }
            } else {
                self.lim_gain += (1.0 - self.lim_gain) * self.lim_rel;
            }
            l *= self.lim_gain;
            r *= self.lim_gain;
        }
        l = l.clamp(-1.0, 1.0);
        r = r.clamp(-1.0, 1.0);
        // Громкость приложения — последней, чтобы работала и в фоне.
        l *= self.vol_gain;
        r *= self.vol_gain;
        (l, r)
    }

    /// Обработка interleaved stereo f32; без аллокаций.
    pub fn process(&mut self, buf: &mut [f32], volume_pct: u16) {
        if buf.len() < 2 {
            return;
        }
        self.vol_target = (volume_pct.min(100) as f32) / 100.0;
        let frames = buf.len() / 2;
        let mut done = 0usize;
        while done < frames {
            let n = (frames - done).min(32);
            self.update_block(n);
            for i in 0..n {
                let idx = (done + i) * 2;
                let (l, r) = self.process_frame(buf[idx], buf[idx + 1]);
                buf[idx] = l;
                buf[idx + 1] = r;
            }
            done += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 48000.0;

    fn sine(freq: f32, amp: f32, frames: usize) -> Vec<f32> {
        let mut b = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / FS).sin();
            b[i * 2] = x;
            b[i * 2 + 1] = x;
        }
        b
    }

    fn rms_amp(buf: &[f32], skip_frames: usize) -> f32 {
        let start = skip_frames * 2;
        let n = (buf.len() - start) / 2;
        if n == 0 {
            return 0.0;
        }
        let mut sum = 0.0f64;
        for i in 0..n {
            let l = buf[start + i * 2] as f64;
            let r = buf[start + i * 2 + 1] as f64;
            sum += (l * l + r * r) * 0.5;
        }
        (sum / n as f64).sqrt() as f32 * std::f32::consts::SQRT_2
    }

    fn db(a: f32, b: f32) -> f32 {
        20.0 * (a.max(1e-9) / b.max(1e-9)).log10()
    }

    fn run(fx: &FxSettings, freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        let mut e = FxEngine::new(FS);
        e.set_settings(fx);
        let mut b = sine(freq, amp, (FS * secs) as usize);
        e.process(&mut b, 100);
        b
    }

    #[test]
    fn flat_is_identity() {
        let mut e = FxEngine::new(FS);
        let fx = FxSettings::default();
        e.set_settings(&fx);
        let mut b = sine(1000.0, 0.5, 4800);
        let orig = b.clone();
        e.process(&mut b, 100);
        assert_eq!(b, orig, "flat preset must be bit-identical at volume 100");
        // enabled = false также прозрачен.
        let mut off = FxSettings::default();
        off.enabled = false;
        let mut e2 = FxEngine::new(FS);
        e2.set_settings(&off);
        let mut b2 = orig.clone();
        e2.process(&mut b2, 100);
        assert_eq!(b2, orig);
    }

    #[test]
    fn peaking_band_gain() {
        let mut fx = FxSettings::default();
        fx.eq_enabled = true;
        fx.auto_preamp = false;
        fx.eq_gains[5] = 6.0; // 1 кГц
        let out = run(&fx, 1000.0, 0.2, 1.0);
        let gain = db(rms_amp(&out, 24000), 0.2);
        assert!((gain - 6.0).abs() < 0.35, "1 kHz gain = {gain}");
        let out2 = run(&fx, 100.0, 0.2, 1.0);
        let g2 = db(rms_amp(&out2, 24000), 0.2);
        assert!(g2.abs() < 1.0, "100 Hz gain = {g2}");
    }

    #[test]
    fn eq_colored_presets_stable() {
        let mut fx = FxSettings::default();
        fx.apply_preset("rock");
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        let mut b = vec![0.12f32; 4800 * 2];
        for (i, x) in b.iter_mut().enumerate() {
            *x = ((i as f32 * 0.37).sin() * 0.6 + (i as f32 * 0.011).cos() * 0.3).clamp(-0.9, 0.9);
        }
        e.process(&mut b, 100);
        assert!(b.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }

    #[test]
    fn low_shelf_and_treble() {
        let mut fx = FxSettings::default();
        fx.auto_preamp = false;
        fx.bass_enabled = true;
        fx.bass_gain_db = 6.0;
        fx.bass_freq_hz = 100.0;
        let out = run(&fx, 50.0, 0.15, 1.0);
        assert!((db(rms_amp(&out, 24000), 0.15) - 6.0).abs() < 1.2);
        fx.treble_enabled = true;
        fx.treble_gain_db = 6.0;
        fx.treble_freq_hz = 8000.0;
        let out = run(&fx, 12000.0, 0.1, 1.0);
        assert!(db(rms_amp(&out, 24000), 0.1) > 2.0);
    }

    #[test]
    fn bass_boost_sub_adds_lows() {
        let mut fx = FxSettings::default();
        fx.auto_preamp = false;
        fx.bb_enabled = true;
        fx.bb_mode = "sub".into();
        fx.bb_gain_db = 9.0;
        fx.bb_freq_hz = 80.0;
        fx.bb_mix_pct = 100.0;
        let low_base = run(&FxSettings::default(), 60.0, 0.1, 1.0);
        let low_sub = run(&fx, 60.0, 0.1, 1.0);
        assert!(db(rms_amp(&low_sub, 24000), rms_amp(&low_base, 24000)) > 3.0);
        let hi_base = run(&FxSettings::default(), 5000.0, 0.1, 1.0);
        let hi_sub = run(&fx, 5000.0, 0.1, 1.0);
        assert!(db(rms_amp(&hi_sub, 24000), rms_amp(&hi_base, 24000)).abs() < 0.3);
    }

    #[test]
    fn width_zero_is_mono_and_200_doubles_side() {
        let mut fx = FxSettings::default();
        fx.width_enabled = true;
        fx.width_pct = 0.0;
        let mut b = sine(1000.0, 0.2, 2400);
        // L и R в противофазе: после width=0 оба канала равны (mono).
        for i in 0..b.len() / 2 {
            b[i * 2 + 1] = -b[i * 2];
        }
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        e.process(&mut b, 100);
        for i in 2000..b.len() / 2 {
            assert!((b[i * 2] - b[i * 2 + 1]).abs() < 1e-3);
        }
        // width=200 удваивает S-канал.
        fx.width_pct = 200.0;
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        let mut b2 = sine(1000.0, 0.05, 4800);
        for i in 0..b2.len() / 2 {
            b2[i * 2 + 1] = -b2[i * 2];
        }
        let orig = b2.clone();
        e.process(&mut b2, 100);
        let i = 4000;
        let s0 = (orig[i * 2] - orig[i * 2 + 1]) * 0.5;
        let s1 = (b2[i * 2] - b2[i * 2 + 1]) * 0.5;
        assert!((s1 / s0 - 2.0).abs() < 0.1, "S ratio {}", s1 / s0);
    }

    #[test]
    fn bass_mono_kills_low_side() {
        let mut fx = FxSettings::default();
        fx.bass_mono_enabled = true;
        fx.bass_mono_hz = 120.0;
        let frames = 48000usize;
        let mk = |freq: f32| {
            let mut b = vec![0.0f32; frames * 2];
            for i in 0..frames {
                let x = 0.2 * (2.0 * std::f32::consts::PI * freq * i as f32 / FS).sin();
                b[i * 2] = x;
                b[i * 2 + 1] = -x; // чистый side-сигнал
            }
            let mut e = FxEngine::new(FS);
            e.set_settings(&fx);
            e.process(&mut b, 100);
            let mut side = vec![0.0f64; frames - 24000];
            for i in 24000..frames {
                let s = ((b[i * 2] - b[i * 2 + 1]) * 0.5) as f64;
                side[i - 24000] = s * s;
            }
            (side.iter().sum::<f64>() / side.len() as f64).sqrt() as f32
        };
        let low = mk(60.0);
        let hi = mk(5000.0);
        let raw = 0.2 / 2.0f64.sqrt() as f32; // RMS side после M/S для синуса 0.2
        assert!(low < raw * 0.2, "low side not suppressed: {low} vs {raw}");
        assert!((hi - raw).abs() / raw < 0.1, "5k side changed: {hi} vs {raw}");
    }

    #[test]
    fn crossfeed_bleeds_to_opposite_channel() {
        let mut fx = FxSettings::default();
        fx.cf_enabled = true;
        fx.cf_fc_hz = 700.0;
        fx.cf_level_db = 6.0;
        fx.cf_delay_ms = 0.4;
        fx.cf_dry_pct = 100.0;
        let frames = 24000usize;
        let mut b = vec![0.0f32; frames * 2];
        for i in 0..frames {
            b[i * 2] = 0.3 * (2.0 * std::f32::consts::PI * 200.0 * i as f32 / FS).sin();
            b[i * 2 + 1] = 0.0;
        }
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        e.process(&mut b, 100);
        let r_rms: f32 = (0..frames).map(|i| b[i * 2 + 1]).map(|x| x * x).sum::<f32>() / frames as f32;
        assert!(r_rms.sqrt() > 0.02, "crossfeed should bleed into R: {}", r_rms.sqrt());
        // На 8 кГц ВЧ в R ослаблены сильнее, чем НЧ.
        let mut hi = vec![0.0f32; frames * 2];
        for i in 0..frames {
            hi[i * 2] = 0.3 * (2.0 * std::f32::consts::PI * 8000.0 * i as f32 / FS).sin();
        }
        let mut e2 = FxEngine::new(FS);
        e2.set_settings(&fx);
        e2.process(&mut hi, 100);
        let hi_rms: f32 = (0..frames).map(|i| hi[i * 2 + 1]).map(|x| x * x).sum::<f32>() / frames as f32;
        assert!(r_rms.sqrt() > hi_rms.sqrt() * 2.0);
    }

    #[test]
    fn channel_delay_shifts() {
        let mut fx = FxSettings::default();
        fx.delay_enabled = true;
        fx.delay_left_ms = 5.0;
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        let mut b = vec![0.0f32; 2000 * 2];
        b[0] = 1.0; // импульс в L на нуле
        e.process(&mut b, 100);
        let peak = (0..2000).max_by_key(|&i| (b[i * 2].abs() * 1e6) as i32).unwrap();
        assert!((peak as i32 - 240).abs() <= 2, "impulse at {peak}");
    }

    #[test]
    fn reverb_tail_decays() {
        let mut fx = FxSettings::default();
        fx.rev_enabled = true;
        fx.rev_preset = "hall".into();
        fx.rev_room_size = 400.0;
        fx.rev_field = 18.0;
        fx.rev_damping = 40.0;
        fx.rev_decay_s = 2.4;
        fx.rev_predelay_ms = 35.0;
        fx.rev_wet_pct = 50.0;
        fx.rev_dry_pct = 0.0;
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        let frames = 48000usize;
        let mut b = vec![0.0f32; frames * 2];
        // Дадим тракту прогреться и подадим импульс.
        let mut warm = vec![0.0f32; 4800 * 2];
        e.process(&mut warm, 100);
        b[0] = 0.8;
        b[1] = 0.8;
        e.process(&mut b, 100);
        let energy = |a: usize, z: usize| -> f32 {
            (a..z).map(|i| b[i * 2] * b[i * 2] + b[i * 2 + 1] * b[i * 2 + 1]).sum::<f32>()
        };
        let early = energy(2000, 6000);
        let late = energy(30000, 40000);
        assert!(early > 1e-6, "no reverb tail: {early}");
        assert!(late < early, "tail should decay: {early} -> {late}");
        // wet = 0 → сухой сигнал без изменений.
        let mut dry = FxSettings::default();
        dry.rev_enabled = true;
        dry.rev_wet_pct = 0.0;
        let mut e2 = FxEngine::new(FS);
        e2.set_settings(&dry);
        let mut b2 = sine(440.0, 0.3, 4800);
        let orig = b2.clone();
        e2.process(&mut b2, 100);
        let maxdiff = b2.iter().zip(orig.iter()).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(maxdiff < 1e-5, "dry path changed: {maxdiff}");
    }

    #[test]
    fn dynamic_boost_lifts_quiet() {
        let mut fx = FxSettings::default();
        fx.boost_enabled = true;
        fx.boost_strength = 100.0;
        let quiet_amp = 0.01; // -40 дБ
        let out = run(&fx, 1000.0, quiet_amp, 1.0);
        let gain = db(rms_amp(&out, 24000), quiet_amp);
        assert!(gain > 0.5, "quiet should be lifted: {gain} dB");
        let loud_amp = 0.5; // -6 дБ
        let out2 = run(&fx, 1000.0, loud_amp, 1.0);
        let g2 = db(rms_amp(&out2, 24000), loud_amp);
        assert!(g2.abs() < 0.3, "loud must stay: {g2} dB");
    }

    #[test]
    fn compressor_reduces_over_threshold() {
        let mut fx = FxSettings::default();
        fx.comp_enabled = true;
        fx.comp_threshold_db = -18.0;
        fx.comp_ratio = 4.0;
        fx.comp_attack_ms = 5.0;
        fx.comp_release_ms = 100.0;
        fx.comp_knee_db = 0.0;
        fx.comp_makeup_db = 0.0;
        let amp = 0.5; // -6 дБ peak → over = 12 dB, GR = 9 dB
        let out = run(&fx, 1000.0, amp, 1.0);
        let gr = db(rms_amp(&out, 24000), amp);
        assert!((gr + 9.0).abs() < 1.2, "GR = {gr} dB");
        fx.comp_threshold_db = 0.0;
        let out2 = run(&fx, 1000.0, 0.1, 1.0);
        assert!(db(rms_amp(&out2, 24000), 0.1).abs() < 0.3);
    }

    #[test]
    fn limiter_ceils() {
        let mut fx = FxSettings::default();
        fx.out_gain_db = 12.0;
        fx.lim_enabled = true;
        fx.lim_threshold_db = -0.5;
        let out = run(&fx, 1000.0, 0.3, 0.5);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let ceiling = 10f32.powf(-0.5 / 20.0);
        assert!(peak <= ceiling + 0.002, "peak {peak} > {ceiling}");
        assert!(out.iter().all(|x| x.is_finite()));
        // Без лимитера — жёсткий клиппинг до ±1.
        fx.lim_enabled = false;
        let out2 = run(&fx, 1000.0, 0.3, 0.5);
        let peak2 = out2.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak2 > 0.99 && peak2 <= 1.0);
    }

    #[test]
    fn smoothing_no_jumps() {
        let mut fx = FxSettings::default();
        fx.eq_enabled = true;
        fx.auto_preamp = false;
        let mut e = FxEngine::new(FS);
        e.set_settings(&fx);
        let mut a = sine(1000.0, 0.3, 2400);
        e.process(&mut a, 100);
        fx.eq_gains[5] = 12.0;
        e.set_settings(&fx);
        let mut b = sine(1000.0, 0.3, 2400);
        e.process(&mut b, 100);
        // Последний отсчёт первого буфера и первый второго не должны прыгать.
        let tail = a[a.len() - 2];
        let head = b[0];
        assert!((tail - head).abs() < 0.2, "jump {tail} -> {head}");
        assert!(b.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn presets_are_complete_and_titles_nonempty() {
        for (id, title) in PRESETS {
            assert!(!title.is_empty());
            let mut f = FxSettings::default();
            f.enabled = false;
            f.apply_preset(id);
            assert_eq!(f.preset, *id);
            assert!(!f.enabled, "preset must not touch master switch");
            if *id == "flat" {
                assert!(is_flat(&f));
            } else if *id != "user" {
                assert!(!is_flat(&f), "preset {id} should enable something");
            }
        }
    }

    #[test]
    fn rev_cf_presets_values() {
        let mut f = FxSettings::default();
        set_rev_preset(&mut f, "cathedral");
        assert_eq!(f.rev_preset, "cathedral");
        assert_eq!(f.rev_room_size, 1000.0);
        assert_eq!(f.rev_decay_s, 6.0);
        set_cf_preset(&mut f, "meier");
        assert_eq!(f.cf_preset, "meier");
        assert_eq!(f.cf_level_db, 9.5);
        f.rev_room_size = 333.0;
        set_rev_preset(&mut f, "custom");
        assert_eq!(f.rev_preset, "custom");
        assert_eq!(f.rev_room_size, 333.0);
    }

    #[test]
    fn json_roundtrip_clamps_and_garbage() {
        let f = FxSettings::default();
        assert_eq!(fx_from_json(None), f);
        assert_eq!(fx_from_json(Some(&json!({}))), f);
        assert_eq!(fx_from_json(Some(&json!("oops"))), f);
        let mut c = FxSettings::default();
        c.apply_preset("hall");
        c.enabled = false;
        c.eq_gains[3] = 4.5;
        c.bb_q = 2.3;
        c.cf_delay_ms = 0.35;
        c.rev_room_size = 555.0;
        let j = fx_to_json(&c);
        assert_eq!(fx_from_json(Some(&j)), c);
        let bad = json!({
            "enabled": "yes", "preset": "bogus", "preamp_db": 999, "bb_q": 0.01,
            "bb_mode": "nope", "eq_gains": [50, -50, 1.2], "rev_room_size": -5,
            "comp_ratio": 99, "eq_enabled": true, "sur_mode": "field"
        });
        let got = fx_from_json(Some(&bad));
        assert!(got.enabled);
        assert_eq!(got.preset, "flat");
        assert_eq!(got.preamp_db, 12.0);
        assert_eq!(got.bb_q, 0.5);
        assert_eq!(got.bb_mode, "shelf");
        assert_eq!(got.eq_gains[0], 12.0);
        assert_eq!(got.eq_gains[1], -12.0);
        assert_eq!(got.eq_gains[2], 1.0);
        assert_eq!(got.eq_gains[3], 0.0);
        assert_eq!(got.rev_room_size, 10.0);
        assert_eq!(got.comp_ratio, 10.0);
        assert!(got.eq_enabled);
        assert_eq!(got.sur_mode, "field");
    }

    #[test]
    fn process_and_set_settings_do_not_allocate() {
        let mut e = FxEngine::new(FS);
        let mut fx = FxSettings::default();
        fx.apply_preset("rock");
        let mut b = sine(440.0, 0.2, 4800);
        // Буфер и настройки готовы заранее; горячий путь не должен выделять
        // память (глобальный счётчик из tests/alloc_counter в lib.rs).
        crate::reset_alloc_count();
        e.set_settings(&fx);
        e.process(&mut b, 70);
        let n = crate::alloc_count();
        assert_eq!(n, 0, "hot path allocated {n} times");
        assert!(b.iter().all(|x| x.is_finite()));
    }
}
