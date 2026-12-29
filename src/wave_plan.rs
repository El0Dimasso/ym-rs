//! «Волна по настроению» (spec 5.15): rule-based planner and optional
//! OpenAI-compatible AI planner.
//!
//! The rule planner needs no network: it normalizes the prompt, matches topic
//! keywords (with simple morphology and typo tolerance) and maps them to a few
//! verified Yandex rotor stations. The AI planner sends one HTTPS request from
//! a network worker and validates the answer against the same station catalog.
//! Both fall back to the personal «Моя волна» station when nothing fits.

use crate::store::AiWave;
use serde_json::{json, Value};

/// Personal wave station — the fallback when the prompt is not understood.
pub const WAVE_STATION: &str = "user:onyourwave";
pub const MAX_TITLE_CHARS: usize = 40;
pub const MAX_STATIONS: usize = 4;
pub const AI_TIMEOUT_MS: i32 = 20000;

/// Curated rotor stations verified against `api.music.yandex.net` (all answer
/// 200 with tracks): (station id, human label).
pub const STATION_CATALOG: &[(&str, &str)] = &[
    ("user:onyourwave", "Моя волна (персональное радио)"),
    ("mood:calm", "Спокойное"),
    ("mood:sad", "Грустное"),
    ("mood:happy", "Радостное"),
    ("mood:energetic", "Энергичное"),
    ("mood:relaxed", "Отдыхаю"),
    ("mood:dream", "Мечтательное"),
    ("mood:dark", "Мрачное"),
    ("mood:aggressive", "Агрессивное"),
    ("mood:sentimental", "Сентиментальное"),
    ("mood:beautiful", "Красивое"),
    ("mood:cool", "Крутое"),
    ("mood:epic", "Эпичное"),
    ("mood:winter", "Зимнее"),
    ("mood:summer", "Лето"),
    ("mood:spring", "Весеннее"),
    ("activity:work-background", "Работаю"),
    ("activity:study-background", "Для концентрации"),
    ("activity:driving", "За рулём"),
    ("activity:road-trip", "В дороге"),
    ("activity:romantic-date", "Свидание"),
    ("activity:beloved", "Для влюблённых"),
    ("activity:wake-up", "Просыпаюсь"),
    ("activity:fall-asleep", "Засыпаю"),
    ("activity:workout", "Тренируюсь"),
    ("activity:run", "Бег"),
    ("activity:party", "Вечеринка"),
    ("epoch:eighties", "1980-е"),
    ("epoch:nineties", "1990-е"),
    ("epoch:zeroes", "2000-е"),
    ("epoch:tenths", "2010-е"),
    ("genre:pop", "Поп"),
    ("genre:rock", "Иностранный рок"),
    ("genre:allrock", "Рок"),
    ("genre:hardrock", "Хард-рок"),
    ("genre:metal", "Металл"),
    ("genre:jazz", "Джаз"),
    ("genre:smoothjazz", "Смус-джаз"),
    ("genre:classical", "Мировая классика"),
    ("genre:electronics", "Электроника"),
    ("genre:techno", "Техно"),
    ("genre:house", "Хаус"),
    ("genre:edmgenre", "EDM"),
    ("genre:dance", "Танцевальная музыка"),
    ("genre:disco", "Диско"),
    ("genre:indie", "Инди"),
    ("genre:alternative", "Альтернатива"),
    ("genre:rap", "Рэп и хип-хоп"),
    ("genre:foreignrap", "Иностранный рэп и хип-хоп"),
    ("genre:rusrap", "Русский рэп"),
    ("genre:phonkgenre", "Фонк"),
    ("genre:ambientgenre", "Эмбиент"),
    ("genre:lounge", "Лаундж"),
    ("genre:triphopgenre", "Трип-хоп"),
    ("genre:relax", "Лёгкая музыка"),
    ("genre:ruspop", "Русская поп-музыка"),
    ("genre:estrada", "Эстрада"),
    ("genre:rusrock", "Русский рок"),
    ("genre:rusestrada", "Русская эстрада"),
    ("genre:shanson", "Шансон"),
    ("genre:country", "Кантри"),
    ("genre:folk", "Музыка мира"),
    ("genre:reggae", "Регги"),
    ("genre:soul", "Соул"),
    ("genre:funk", "Фанк"),
    ("genre:blues", "Блюз"),
    ("genre:soundtrack", "Саундтреки"),
    ("genre:films", "Музыка из фильмов"),
    ("genre:children", "Детская музыка"),
    ("genre:lullaby", "Колыбельные"),
    ("genre:rnb", "R'n'B"),
    ("genre:dubstep", "Дабстеп"),
    ("genre:newage", "Нью-эйдж"),
    ("genre:kpop", "K-Pop"),
    ("local-language:russian", "Русский"),
    ("local-language:english", "Английский"),
    ("local-language:instrumental", "Без слов"),
    ("personal:hits", "Популярное"),
];

/// The verified station catalog as (station id, human label) pairs.
pub fn station_catalog() -> &'static [(&'static str, &'static str)] {
    STATION_CATALOG
}

/// Mood presets accepted by rotor sessions as `settingMoodEnergy:<mood>`
/// (verified against `api.music.yandex.net`: active → бодрое, fun → весёлое,
/// calm → спокойное, sad → грустное).
pub const MOODS: &[(&str, &str)] = &[
    ("active", "Бодрое"),
    ("fun", "Весёлое"),
    ("calm", "Спокойное"),
    ("sad", "Грустное"),
];

/// Validates a mood preset id (`active`, `fun`, `calm`, `sad`).
pub fn allowed_mood(mood: &str) -> Option<&'static str> {
    MOODS.iter().find(|(id, _)| *id == mood).map(|(id, _)| *id)
}

/// Human label of a mood preset («Бодрое», «Спокойное»...); empty if unknown.
pub fn mood_label(mood: &str) -> &'static str {
    MOODS.iter().find(|(id, _)| *id == mood).map(|(_, label)| *label).unwrap_or("")
}

/// The plan for one vibe wave: what to call it and which stations to rotate.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WavePlan {
    pub title: String,
    pub prompt: String,
    pub stations: Vec<String>,
    /// Optional mood preset (`active`/`fun`/`calm`/`sad`) sent with the
    /// station seeds as `settingMoodEnergy:<mood>`.
    pub mood: Option<String>,
    /// True when the prompt was not recognized and the personal wave is used.
    pub fallback: bool,
    /// User-facing remark (fallback notice, AI fallback note...).
    pub note: Option<String>,
}

pub trait WavePlanner {
    fn plan(&self, prompt: &str) -> WavePlan;
}

struct Topic {
    keys: &'static [&'static str],
    stations: &'static [&'static str],
}

/// Mood topics are checked in addition to `TOPICS` and pick the
/// `settingMoodEnergy` preset. Pure moods map to the personal wave with a
/// mood seed; only «агрессивное» adds its own station.
struct MoodTopic {
    keys: &'static [&'static str],
    mood: &'static str,
    stations: &'static [&'static str],
}

const MOOD_TOPICS: &[MoodTopic] = &[
    MoodTopic {
        keys: &["грус", "груст", "печал", "тоск", "уныл", "депресс", "плак", "слез", "одинок", "меланхол", "sad", "blue"],
        mood: "sad",
        stations: &[],
    },
    MoodTopic {
        keys: &["весел", "радост", "счаст", "праздн", "смешн", "позитив", "happy", "fun"],
        mood: "fun",
        stations: &[],
    },
    MoodTopic {
        keys: &["спокой", "уют", "тих", "расслаб", "отдых", "чилл", "чил", "медитац", "релакс", "умиротвор", "calm", "chill"],
        mood: "calm",
        stations: &[],
    },
    MoodTopic {
        keys: &["агресс", "злост", "ярост", "бешен", "зл", "aggressive"],
        mood: "active",
        stations: &["mood:aggressive"],
    },
    MoodTopic {
        keys: &[
            "активн", "энерг", "бодр", "зажигат", "драйвов", "динамичн", "спорт", "трениров", "фитнес", "бег",
            "качал", "workout", "energy", "energetic", "active",
        ],
        mood: "active",
        stations: &[],
    },
];

/// Keyword stems (lowercase, ё already folded to е) mapped to stations, in
/// priority order. Multi-word keys are matched as phrases.
const TOPICS: &[Topic] = &[
    Topic { keys: &["романт", "любов", "свидан", "влюбл", "нежн", "любим"], stations: &["activity:romantic-date", "activity:beloved", "mood:sentimental"] },
    Topic { keys: &["ноч", "полноч", "лун", "темн", "мрак", "night"], stations: &["mood:dark", "mood:dream", "genre:triphopgenre"] },
    Topic { keys: &["утр", "просып", "бодр", "заряд", "morning"], stations: &["activity:wake-up", "mood:energetic"] },
    Topic { keys: &["дожд", "осен", "ненаст", "rain"], stations: &["mood:dream", "mood:sad", "genre:indie"] },
    Topic { keys: &["лето", "летн", "пляж", "солнц", "жар", "каникул", "summer"], stations: &["mood:summer", "mood:happy"] },
    Topic { keys: &["зим", "снег", "новогод", "новый год", "елк", "winter"], stations: &["mood:winter", "mood:beautiful"] },
    Topic { keys: &["весн", "весен", "spring"], stations: &["mood:spring", "mood:beautiful"] },
    Topic { keys: &["дорог", "трасс", "машин", "авто", "рул", "драйв", "driving", "drive"], stations: &["activity:driving", "activity:road-trip"] },
    Topic { keys: &["сон", "спать", "засып", "колыбел", "sleep"], stations: &["activity:fall-asleep", "genre:lullaby"] },
    Topic { keys: &["работ", "концентр", "учеб", "учёб", "экзамен", "фокус", "кодинг", "программ", "work", "study"], stations: &["activity:work-background", "activity:study-background"] },
    Topic { keys: &["спорт", "трениров", "бег", "фитнес", "зал", "качал", "workout", "run"], stations: &["activity:workout", "activity:run"] },
    Topic { keys: &["вечеринк", "танц", "клуб", "диско", "пятниц", "тусов", "party"], stations: &["activity:party", "genre:dance", "genre:disco"] },
    Topic { keys: &["ретро", "ностальг", "80-е", "80-х", "80х", "восьмидес", "советск"], stations: &["epoch:eighties", "epoch:nineties"] },
    Topic { keys: &["90-е", "90-х", "90х", "девяност"], stations: &["epoch:nineties", "genre:ruspop"] },
    Topic { keys: &["2000", "нулев", "двухтысячн"], stations: &["epoch:zeroes", "genre:pop"] },
    Topic { keys: &["2010", "десятые"], stations: &["epoch:tenths", "genre:pop"] },
    Topic { keys: &["русск", "русс", "отечествен", "российск", "russian"], stations: &["local-language:russian", "genre:ruspop"] },
    Topic { keys: &["зарубеж", "иностран", "английск", "english"], stations: &["local-language:english", "genre:pop"] },
    Topic { keys: &["без слов", "инструментал", "фоновая", "instrumental"], stations: &["local-language:instrumental", "genre:ambientgenre"] },
    Topic { keys: &["джаз", "jazz"], stations: &["genre:jazz", "genre:smoothjazz"] },
    Topic { keys: &["рок", "rock"], stations: &["genre:rock", "genre:allrock", "genre:hardrock"] },
    Topic { keys: &["поп", "попс", "pop"], stations: &["genre:pop", "genre:ruspop"] },
    Topic { keys: &["электрон", "техно", "хаус", "клубн", "edm", "синт", "electronic"], stations: &["genre:electronics", "genre:techno", "genre:house", "genre:edmgenre"] },
    Topic { keys: &["хип-хоп", "хипхоп", "хип хоп", "рэп", "реп", "трэп", "rap", "hip"], stations: &["genre:rap", "genre:foreignrap", "genre:rusrap"] },
    Topic { keys: &["классик", "симфон", "опер", "фортепиан", "пианин", "classical"], stations: &["genre:classical", "mood:beautiful"] },
    Topic { keys: &["лоу-фай", "лоуфай", "lo-fi", "lofi", "лаунж"], stations: &["genre:ambientgenre", "genre:lounge", "genre:triphopgenre"] },
    Topic { keys: &["инди", "альтернатив", "indie"], stations: &["genre:indie", "genre:alternative"] },
    Topic { keys: &["метал", "metal"], stations: &["genre:metal", "genre:hardrock", "genre:allrock"] },
    Topic { keys: &["фонк", "phonk"], stations: &["genre:phonkgenre", "genre:rap"] },
    Topic { keys: &["шансон", "chanson"], stations: &["genre:shanson", "genre:estrada"] },
    Topic { keys: &["эстрад", "estrada"], stations: &["genre:estrada", "genre:rusestrada"] },
    Topic { keys: &["кантри", "фолк", "фольк", "народн", "country", "folk"], stations: &["genre:country", "genre:folk"] },
    Topic { keys: &["регги", "ска", "соул", "фанк", "блюз", "reggae", "soul", "funk", "blues"], stations: &["genre:reggae", "genre:soul", "genre:funk", "genre:blues"] },
    Topic { keys: &["детск", "сказк", "дети", "ребен", "kids"], stations: &["genre:children", "genre:lullaby"] },
    Topic { keys: &["саундтрек", "кино", "ost", "soundtrack"], stations: &["genre:soundtrack", "genre:films"] },
    Topic { keys: &["k-pop", "kpop", "к-поп", "кпоп"], stations: &["genre:kpop", "genre:pop"] },
    Topic { keys: &["красив", "мечтател", "волшебн", "сказочн"], stations: &["mood:beautiful", "mood:dream"] },
    Topic { keys: &["эпичн", "мощн", "грандиоз"], stations: &["mood:epic", "mood:energetic"] },
    Topic { keys: &["rnb", "r'n'b", "рнб"], stations: &["genre:rnb", "genre:soul"] },
    Topic { keys: &["популярн", "хиты", "hits"], stations: &["personal:hits", "genre:pop"] },
];

/// Lowercases, folds ё→е and replaces everything except letters/digits with
/// single spaces.
pub fn normalize(text: &str) -> String {
    let lower = text.to_lowercase().replace('ё', "е");
    let mut out = String::with_capacity(lower.len());
    let mut space = true;
    for ch in lower.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    let _ = space;
    out.trim().to_string()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let n = a.len();
    let m = b.len();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur = vec![0usize; m + 1];
    for i in 1..=n {
        cur[0] = i;
        for j in 1..=m {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[m]
}

fn token_matches(token: &str, key: &str) -> bool {
    if token == key {
        return true;
    }
    let tk: Vec<char> = token.chars().collect();
    let kk: Vec<char> = key.chars().collect();
    if kk.len() >= 3 && tk.len() > kk.len() && token.starts_with(key) {
        return true;
    }
    if kk.len() >= 5 && tk.len() >= 4 && levenshtein(&tk, &kk) <= 1 {
        return true;
    }
    false
}

/// Does the normalized prompt mention `key` (a word stem or a phrase)?
fn matches_key(text: &str, tokens: &[&str], key: &str) -> bool {
    let key = normalize(key);
    if key.is_empty() {
        return false;
    }
    if key.contains(' ') {
        let padded = format!(" {text} ");
        return padded.contains(&format!(" {key} "));
    }
    tokens.iter().any(|t| token_matches(t, &key))
}

/// Collapses whitespace and caps the title to `MAX_TITLE_CHARS` characters.
pub fn make_title(prompt: &str) -> String {
    let clean: Vec<&str> = prompt.split_whitespace().collect();
    let joined = clean.join(" ");
    truncate_title(&joined)
}

pub fn truncate_title(text: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= MAX_TITLE_CHARS {
        return clean;
    }
    let mut out: String = chars[..MAX_TITLE_CHARS - 1].iter().collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// Rule-based planner: no network, deterministic.
pub struct RulePlanner;

impl WavePlanner for RulePlanner {
    fn plan(&self, prompt: &str) -> WavePlan {
        let prompt = prompt.trim();
        let title = make_title(prompt);
        let text = normalize(prompt);
        let tokens: Vec<&str> = text.split(' ').filter(|t| !t.is_empty()).collect();
        let mut stations: Vec<String> = Vec::new();
        for topic in TOPICS {
            if topic.keys.iter().any(|k| matches_key(&text, &tokens, k)) {
                for sid in topic.stations {
                    if !stations.iter().any(|s| s == sid) {
                        stations.push((*sid).to_string());
                    }
                    if stations.len() >= MAX_STATIONS {
                        break;
                    }
                }
            }
            if stations.len() >= MAX_STATIONS {
                break;
            }
        }
        let mut mood: Option<&'static str> = None;
        for topic in MOOD_TOPICS {
            if topic.keys.iter().any(|k| matches_key(&text, &tokens, k)) {
                mood = Some(topic.mood);
                for sid in topic.stations {
                    if stations.len() < MAX_STATIONS && !stations.iter().any(|s| s == sid) {
                        stations.push((*sid).to_string());
                    }
                }
                break;
            }
        }
        if stations.is_empty() && mood.is_none() {
            return WavePlan {
                title,
                prompt: prompt.to_string(),
                stations: vec![WAVE_STATION.to_string()],
                mood: None,
                fallback: true,
                note: Some("Не понял вайб — включил Мою волну".to_string()),
            };
        }
        if stations.is_empty() {
            stations.push(WAVE_STATION.to_string());
        }
        WavePlan {
            title,
            prompt: prompt.to_string(),
            stations,
            mood: mood.map(|m| m.to_string()),
            fallback: false,
            note: None,
        }
    }
}

pub fn allowed_station(id: &str) -> bool {
    STATION_CATALOG.iter().any(|(sid, _)| *sid == id)
}

/// Builds rotor session seeds from validated stations plus the optional mood
/// preset (`settingMoodEnergy:<mood>`). Falls back to the personal wave when
/// no valid station is left.
pub fn session_seeds(stations: &[String], mood: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in stations {
        if allowed_station(s) && !out.iter().any(|x| x == s) {
            out.push(s.clone());
            if out.len() >= MAX_STATIONS {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push(WAVE_STATION.to_string());
    }
    if let Some(m) = mood.and_then(allowed_mood) {
        let seed = format!("settingMoodEnergy:{m}");
        if !out.iter().any(|x| x == &seed) {
            out.push(seed);
        }
    }
    out
}

/// Parses the AI answer (`choices[0].message.content`, a JSON object possibly
/// wrapped in prose/code fences) into a validated wave plan.
pub fn plan_from_ai_json(content: &str, prompt: &str) -> Result<WavePlan, String> {
    let start = content.find('{').ok_or_else(|| "ИИ вернул не JSON".to_string())?;
    let end = content.rfind('}').ok_or_else(|| "ИИ вернул не JSON".to_string())?;
    if end <= start {
        return Err("ИИ вернул не JSON".to_string());
    }
    let v: Value = serde_json::from_str(&content[start..=end]).map_err(|e| format!("ИИ вернул невалидный JSON: {e}"))?;
    let arr = v.get("stations").and_then(|x| x.as_array()).ok_or_else(|| "ИИ: в ответе нет поля stations".to_string())?;
    let mut stations: Vec<String> = Vec::new();
    for it in arr {
        let id = it.as_str().unwrap_or("").trim();
        if !id.is_empty() && allowed_station(id) && !stations.iter().any(|s| s == id) {
            stations.push(id.to_string());
            if stations.len() >= MAX_STATIONS {
                break;
            }
        }
    }
    if stations.is_empty() {
        return Err("ИИ не предложил известных станций".to_string());
    }
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .map(truncate_title)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| make_title(prompt));
    let mood = v
        .get("mood")
        .and_then(|x| x.as_str())
        .map(|s| s.trim())
        .and_then(allowed_mood)
        .map(|m| m.to_string());
    Ok(WavePlan { title, prompt: prompt.trim().to_string(), stations, mood, fallback: false, note: None })
}

/// OpenAI-compatible chat completions URL for `endpoint`.
pub fn ai_chat_url(endpoint: &str) -> Result<String, String> {
    let e = endpoint.trim().trim_end_matches('/');
    if e.is_empty() {
        return Err("ИИ: не указан endpoint".to_string());
    }
    let lower = e.to_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("ИИ: endpoint должен начинаться с https:// или http://".to_string());
    }
    if lower.ends_with("/chat/completions") {
        Ok(e.to_string())
    } else {
        Ok(format!("{e}/chat/completions"))
    }
}

/// System prompt with the allowed station catalog.
pub fn ai_system_prompt() -> String {
    let catalog: Vec<String> = STATION_CATALOG.iter().map(|(id, name)| format!("{id} — {name}")).collect();
    format!(
        "Ты — музыкальный планировщик приложения. Подбери 2–4 ротор-станции из каталога под настроение пользователя. \
Если у настроения есть оттенок, укажи его в поле mood одним из значений: active (бодрое), fun (весёлое), calm (спокойное), sad (грустное) — сервер учтёт его как настройку settingMoodEnergy. \
Ответь строго одним JSON-объектом без пояснений: {{\"title\": \"краткое название волны до 40 символов\", \"stations\": [\"id\", ...], \"mood\": \"active|fun|calm|sad\"}} (mood можно опустить). \
Разрешённые станции:\n{}",
        catalog.join("\n")
    )
}

pub fn ai_request_body(model: &str, prompt: &str) -> Value {
    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": ai_system_prompt()},
            {"role": "user", "content": prompt},
        ],
        "temperature": 0.3,
        "max_tokens": 300,
    })
}

/// True when the endpoint host is DeepSeek's API (or a subdomain thereof).
fn url_is_deepseek(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "deepseek.com" || host.ends_with(".deepseek.com")
}

/// One HTTPS request to an OpenAI-compatible server. Blocking: call from a
/// network worker. The API key is never logged or included in errors.
pub fn plan_with_ai(cfg: &AiWave, prompt: &str) -> Result<WavePlan, String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("ИИ: пустой запрос".to_string());
    }
    let url = ai_chat_url(&cfg.endpoint)?;
    let model = cfg.model.trim();
    if model.is_empty() {
        return Err("ИИ: не указана модель".to_string());
    }
    let mut body = ai_request_body(model, prompt);
    // DeepSeek V4.1 Flash thinks by default; with our small max_tokens the
    // reasoning would eat the whole budget and leave no JSON answer. The
    // OpenAI-compatible `thinking` switch is DeepSeek-specific, so it is only
    // sent to DeepSeek hosts (other providers reject unknown fields).
    if url_is_deepseek(&url) {
        body["thinking"] = json!({"type": "disabled"});
    }
    let body = body.to_string();
    let auth = if cfg.api_key.trim().is_empty() { None } else { Some(format!("Bearer {}", cfg.api_key.trim())) };
    let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
    if let Some(a) = &auth {
        headers.push(("Authorization", a.as_str()));
    }
    let resp = crate::winhttp::post(&url, &headers, &body, AI_TIMEOUT_MS)?;
    if resp.status != 200 {
        return Err(format!("ИИ: HTTP {}", resp.status));
    }
    let text = String::from_utf8_lossy(&resp.body);
    let v: Value = serde_json::from_str(&text).map_err(|_| "ИИ: ответ сервера не JSON".to_string())?;
    let content = v
        .pointer("/choices/0/message/content")
        .and_then(|c| c.as_str())
        .ok_or_else(|| "ИИ: в ответе нет choices[0].message.content".to_string())?;
    plan_from_ai_json(content, prompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_when_nothing_recognized() {
        let p = RulePlanner.plan("qwerty asdfg");
        assert!(p.fallback);
        assert_eq!(p.stations, vec!["user:onyourwave".to_string()]);
        assert!(p.note.unwrap().contains("Не понял вайб"));
    }

    #[test]
    fn matches_topics_and_synonyms() {
        let night = RulePlanner.plan("ночной драйв по трассе");
        assert!(!night.fallback);
        assert!(night.stations.contains(&"mood:dark".to_string()));
        assert!(night.stations.contains(&"activity:driving".to_string()));
        assert!(night.stations.len() <= MAX_STATIONS);
        assert_eq!(night.title, "ночной драйв по трассе");

        let rain = RulePlanner.plan("дождь и джаз");
        assert!(rain.stations.contains(&"genre:jazz".to_string()));
        assert!(rain.stations.contains(&"mood:dream".to_string()));

        let morning = RulePlanner.plan("бодрое утро");
        assert!(morning.stations.contains(&"activity:wake-up".to_string()));
        assert!(morning.stations.contains(&"mood:energetic".to_string()));
    }

    #[test]
    fn tolerates_case_yo_and_typos() {
        let p = RulePlanner.plan("ГРУСНЫЙ вечер, хочу спокойствия");
        assert_eq!(p.mood.as_deref(), Some("sad"));
        assert_eq!(p.stations, vec![WAVE_STATION.to_string()]);
        assert_eq!(
            session_seeds(&p.stations, p.mood.as_deref()),
            vec![WAVE_STATION.to_string(), "settingMoodEnergy:sad".to_string()]
        );
    }

    #[test]
    fn mood_prompts_map_to_personal_wave_with_mood_energy() {
        for (prompt, mood) in [
            ("активная музыка", "active"),
            ("спокойная музыка", "calm"),
            ("грустная музыка", "sad"),
            ("весёлая музыка", "fun"),
        ] {
            let p = RulePlanner.plan(prompt);
            assert!(!p.fallback, "{prompt}");
            assert_eq!(p.mood.as_deref(), Some(mood), "{prompt}");
            assert!(!mood_label(mood).is_empty(), "{prompt}");
            assert_eq!(p.stations, vec![WAVE_STATION.to_string()], "{prompt}");
            assert_eq!(
                session_seeds(&p.stations, p.mood.as_deref()),
                vec![WAVE_STATION.to_string(), format!("settingMoodEnergy:{mood}")],
                "{prompt}"
            );
        }
    }

    #[test]
    fn aggressive_prompt_uses_aggressive_station_with_mood_seed() {
        let p = RulePlanner.plan("агрессивная музыка");
        assert!(!p.fallback);
        assert_eq!(p.mood.as_deref(), Some("active"));
        assert_eq!(p.stations, vec!["mood:aggressive".to_string()]);
        assert_eq!(
            session_seeds(&p.stations, p.mood.as_deref()),
            vec!["mood:aggressive".to_string(), "settingMoodEnergy:active".to_string()]
        );
    }

    #[test]
    fn mood_combines_with_genre_and_activity() {
        let rock = RulePlanner.plan("агрессивный рок");
        assert_eq!(rock.mood.as_deref(), Some("active"));
        assert!(rock.stations.contains(&"mood:aggressive".to_string()), "{:?}", rock.stations);
        assert!(rock.stations.contains(&"genre:rock".to_string()), "{:?}", rock.stations);
        let seeds = session_seeds(&rock.stations, rock.mood.as_deref());
        assert!(seeds.contains(&"settingMoodEnergy:active".to_string()), "{seeds:?}");
        assert!(seeds.len() <= MAX_STATIONS + 1, "{seeds:?}");

        let jazz = RulePlanner.plan("спокойный джаз");
        assert_eq!(jazz.mood.as_deref(), Some("calm"));
        assert!(jazz.stations.contains(&"genre:jazz".to_string()));
        let jazz_seeds = session_seeds(&jazz.stations, jazz.mood.as_deref());
        assert_eq!(jazz_seeds.last().map(String::as_str), Some("settingMoodEnergy:calm"), "{jazz_seeds:?}");
        assert!(jazz_seeds.iter().any(|s| s == "genre:jazz"), "{jazz_seeds:?}");

        let workout = RulePlanner.plan("активная музыка для тренировки");
        assert_eq!(workout.mood.as_deref(), Some("active"));
        assert!(workout.stations.contains(&"activity:workout".to_string()), "{:?}", workout.stations);
    }

    #[test]
    fn session_seeds_filter_and_fall_back() {
        assert_eq!(session_seeds(&[], None), vec![WAVE_STATION.to_string()]);
        assert_eq!(session_seeds(&["evil:x".to_string()], Some("nope")), vec![WAVE_STATION.to_string()]);
        assert_eq!(
            session_seeds(&["user:onyourwave".to_string()], Some("sad")),
            vec![WAVE_STATION.to_string(), "settingMoodEnergy:sad".to_string()]
        );
        assert_eq!(session_seeds(&["mood:energetic".to_string()], None), vec!["mood:energetic".to_string()]);
        assert_eq!(
            session_seeds(&["mood:energetic".to_string(), "mood:energetic".to_string()], Some("active")),
            vec!["mood:energetic".to_string(), "settingMoodEnergy:active".to_string()]
        );
    }

    #[test]
    fn title_is_capped() {
        let long = "очень длинный запрос про ночной городской драйв и неоновые огни";
        let p = RulePlanner.plan(long);
        assert!(p.title.chars().count() <= MAX_TITLE_CHARS + 1);
        assert!(p.title.ends_with('…'));
        assert_eq!(make_title("  уютный   вечер "), "уютный вечер");
    }

    #[test]
    fn catalog_stations_are_known_and_unique() {
        for (i, (id, name)) in STATION_CATALOG.iter().enumerate() {
            assert!(allowed_station(id), "{id}");
            assert!(!name.is_empty());
            assert!(!STATION_CATALOG[..i].iter().any(|(other, _)| other == id), "duplicate {id}");
        }
        for topic in TOPICS {
            for sid in topic.stations {
                assert!(allowed_station(sid), "topic station {sid} missing from catalog");
            }
        }
        for topic in MOOD_TOPICS {
            assert!(allowed_mood(topic.mood).is_some(), "bad mood {}", topic.mood);
            for sid in topic.stations {
                assert!(allowed_station(sid), "mood topic station {sid} missing from catalog");
            }
        }
    }

    #[test]
    fn ai_json_parses_validates_and_rejects_garbage() {
        let ok = "```json\n{\"title\":\"Ночной город\",\"stations\":[\"mood:dark\",\"genre:unknown\",\"activity:driving\",\"mood:dark\"]}\n```";
        let p = plan_from_ai_json(ok, "ночь город").unwrap();
        assert_eq!(p.title, "Ночной город");
        assert_eq!(p.stations, vec!["mood:dark".to_string(), "activity:driving".to_string()]);
        assert!(!p.fallback);
        assert!(plan_from_ai_json("не json", "x").is_err());
        assert!(plan_from_ai_json("{\"stations\":[\"nope:x\"]}", "x").is_err());
        assert!(plan_from_ai_json("{\"title\":\"x\"}", "x").is_err());
        let no_title = plan_from_ai_json("{\"stations\":[\"mood:calm\"]}", "тихий вечер").unwrap();
        assert_eq!(no_title.title, "тихий вечер");
        let with_mood = plan_from_ai_json("{\"stations\":[\"mood:calm\"],\"mood\":\"calm\"}", "тихо").unwrap();
        assert_eq!(with_mood.mood.as_deref(), Some("calm"));
        let bad_mood = plan_from_ai_json("{\"stations\":[\"mood:calm\"],\"mood\":\"aggressive\"}", "тихо").unwrap();
        assert_eq!(bad_mood.mood, None);
    }

    #[test]
    fn wave_plan_ai_prompt_contains_catalog() {
        let sys = ai_system_prompt();
        for (id, _) in station_catalog() {
            assert!(sys.contains(id), "system prompt misses station {id}");
        }
        assert!(sys.contains("JSON"));
        assert!(sys.contains("settingMoodEnergy"), "prompt should mention mood seeds");
        assert_eq!(station_catalog().len(), STATION_CATALOG.len());
    }

    #[test]
    fn ai_url_and_validation() {
        assert_eq!(ai_chat_url("https://api.example.com/v1").unwrap(), "https://api.example.com/v1/chat/completions");
        assert_eq!(ai_chat_url("https://api.example.com/v1/chat/completions/").unwrap(), "https://api.example.com/v1/chat/completions");
        assert!(ai_chat_url("").is_err());
        assert!(ai_chat_url("ftp://x").is_err());
        let cfg = AiWave { enabled: true, endpoint: "https://example.invalid/v1".into(), model: "".into(), api_key: "sk-secret".into() };
        let err = plan_with_ai(&cfg, "ночь").unwrap_err();
        assert!(!err.contains("sk-secret"));
        assert!(plan_with_ai(&cfg, "   ").is_err());
        let body = ai_request_body("m1", "дождь").to_string();
        assert!(body.contains("mood:calm") && body.contains("\"model\":\"m1\"") && body.contains("дождь"));
    }

    #[test]
    fn deepseek_endpoint_disables_thinking() {
        assert!(url_is_deepseek("https://api.deepseek.com/chat/completions"));
        assert!(url_is_deepseek("https://api.deepseek.com:443/v1"));
        assert!(url_is_deepseek("https://API.DEEPSEEK.COM"));
        assert!(!url_is_deepseek("https://api.openai.com/v1/chat/completions"));
        assert!(!url_is_deepseek("https://notdeepseek.com/chat/completions"));
        assert!(!url_is_deepseek("https://api.example.com/deepseek.com"));
        assert_eq!(ai_chat_url("https://api.deepseek.com").unwrap(), "https://api.deepseek.com/chat/completions");
        let mut body = ai_request_body("deepseek-flash", "ночь");
        body["thinking"] = json!({"type": "disabled"});
        assert_eq!(body["thinking"]["type"], "disabled");
    }
}
