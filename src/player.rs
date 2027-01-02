//! Playback queue logic: shuffle, repeat, history, planned lookahead.

use crate::api;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Playlist { owner_uid: String, kind: u64 },
    Album(String),
    Artist(String),
    Search,
    Liked,
    Wave,
    /// «Волна по настроению»: carries the user's original prompt.
    Vibe(String),
    Feed,
    /// Personal sub-genre mix («Мои миксы»): a finite queue of its tracks.
    Mix(String),
    /// Сохранённое «Радио по треку» (id = seed.id).
    Radio(String),
    /// Spotify profile liked / recommendation tracks resolved to Yandex ids.
    Spotify,
    SpotifyPlaylist,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NextAction {
    Play(usize),
    WaveNeedBatch,
    Stop,
}

#[derive(Clone, Debug)]
pub struct Queue {
    pub items: Vec<api::Track>,
    pub source: Source,
    pub order: Vec<usize>,
    pub pos: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub history: Vec<usize>,
    /// Для каждого элемента `items`: true — трек добавлен радио-продолжением
    /// («Моя волна»), false — трек исходной очереди.
    pub radio: Vec<bool>,
}

fn shuffle_range(order: &mut [usize], rng: &mut dyn FnMut(usize) -> usize) {
    if order.len() < 2 {
        return;
    }
    for i in (1..order.len()).rev() {
        let j = rng(i + 1) % (i + 1);
        order.swap(i, j);
    }
}

impl Queue {
    pub fn new(items: Vec<api::Track>, source: Source) -> Queue {
        let order = (0..items.len()).collect();
        let radio = vec![false; items.len()];
        Queue { items, source, order, pos: 0, shuffle: false, repeat: Repeat::Off, history: Vec::new(), radio }
    }

    pub fn play_context(
        items: Vec<api::Track>,
        start: usize,
        source: Source,
        shuffle: bool,
        rng: &mut dyn FnMut(usize) -> usize,
    ) -> Queue {
        let n = items.len();
        let mut q = Queue::new(items, source);
        if n == 0 {
            q.shuffle = shuffle;
            return q;
        }
        let start = start.min(n - 1);
        if shuffle {
            let mut rest: Vec<usize> = (0..n).filter(|&i| i != start).collect();
            shuffle_range(&mut rest, rng);
            let mut order = Vec::with_capacity(n);
            order.push(start);
            order.extend(rest);
            q.order = order;
            q.pos = 0;
            q.shuffle = true;
        } else {
            q.pos = start;
        }
        q
    }

    pub fn current(&self) -> Option<&api::Track> {
        self.current_item_index().and_then(|i| self.items.get(i))
    }

    pub fn current_item_index(&self) -> Option<usize> {
        self.order.get(self.pos).copied()
    }

    pub fn current_pos(&self) -> Option<usize> {
        if self.pos < self.order.len() { Some(self.pos) } else { None }
    }

    /// True for both the personal wave and a vibe wave: both ask the network
    /// for another batch when the queue runs dry.
    pub fn is_wave(&self) -> bool {
        matches!(self.source, Source::Wave | Source::Vibe(_))
    }

    pub fn next(&mut self, auto: bool) -> NextAction {
        if self.order.is_empty() {
            return if self.is_wave() { NextAction::WaveNeedBatch } else { NextAction::Stop };
        }
        if auto && self.repeat == Repeat::One {
            let idx = self.order[self.pos.min(self.order.len() - 1)];
            return NextAction::Play(idx);
        }
        if self.pos + 1 < self.order.len() {
            self.history.push(self.pos);
            self.pos += 1;
            return NextAction::Play(self.order[self.pos]);
        }
        if self.repeat == Repeat::All || (self.repeat == Repeat::One && !auto) {
            self.history.push(self.pos);
            self.pos = 0;
            return NextAction::Play(self.order[0]);
        }
        if self.is_wave() { NextAction::WaveNeedBatch } else { NextAction::Stop }
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.order.is_empty() {
            return None;
        }
        if let Some(p) = self.history.pop() {
            self.pos = p.min(self.order.len() - 1);
            return Some(self.order[self.pos]);
        }
        if self.pos == 0 {
            return None;
        }
        self.pos -= 1;
        Some(self.order[self.pos])
    }

    pub fn set_shuffle(&mut self, on: bool, rng: &mut dyn FnMut(usize) -> usize) {
        let cur = self.current_item_index();
        let n = self.items.len();
        self.shuffle = on;
        self.history.clear();
        if let Some(c) = cur {
            let mut rest: Vec<usize> = (0..n).filter(|&i| i != c).collect();
            if on {
                shuffle_range(&mut rest, rng);
            }
            let mut order = Vec::with_capacity(n);
            order.push(c);
            order.extend(rest);
            self.order = order;
            self.pos = 0;
        } else if on {
            let mut order: Vec<usize> = (0..n).collect();
            shuffle_range(&mut order, rng);
            self.order = order;
            self.pos = 0;
        } else {
            self.order = (0..n).collect();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }

    pub fn planned(&self, n: usize) -> Vec<usize> {
        let len = self.order.len();
        let mut out = Vec::new();
        if len == 0 || n == 0 || self.pos >= len {
            return out;
        }
        for step in 1..len {
            if out.len() >= n {
                break;
            }
            let p = self.pos + step;
            if p < len {
                out.push(self.order[p]);
            } else if self.repeat == Repeat::All {
                out.push(self.order[p - len]);
            } else {
                break;
            }
        }
        out
    }

    pub fn append(&mut self, items: Vec<api::Track>) {
        let base = self.items.len();
        let added = items.len();
        self.items.extend(items);
        self.radio.resize(self.items.len(), false);
        for i in 0..added {
            self.order.push(base + i);
        }
    }

    /// Добавляет треки, подобранные радио-продолжением, и помечает их «Моя волна».
    pub fn append_radio(&mut self, items: Vec<api::Track>) {
        // У «Моей волны» и волны по настроению вся очередь и так волна —
        // пометок радио-продолжения там быть не должно.
        if self.is_wave() {
            self.append(items);
            return;
        }
        let base = self.items.len();
        let added = items.len();
        self.items.extend(items);
        self.radio.resize(self.items.len(), false);
        if let Some(tail) = self.radio.get_mut(base..) {
            tail.fill(true);
        }
        for i in 0..added {
            self.order.push(base + i);
        }
    }

    /// true, если элемент очереди `item_idx` подобран «Моей волной».
    pub fn is_radio_item(&self, item_idx: usize) -> bool {
        self.radio.get(item_idx).copied().unwrap_or(false)
    }

    /// Сколько треков в очереди подобрала «Моя волна».
    pub fn radio_count(&self) -> usize {
        self.radio.iter().filter(|&&r| r).count()
    }

    pub fn set_repeat(&mut self, r: Repeat) {
        self.repeat = r;
    }

    /// Inserts tracks right after the current item in playback order
    /// («Играть следующим»). An empty queue behaves like `append`.
    pub fn insert_next(&mut self, tracks: Vec<api::Track>) -> bool {
        if tracks.is_empty() {
            return false;
        }
        if self.order.is_empty() {
            self.append(tracks);
            return true;
        }
        let base = self.items.len();
        let added = tracks.len();
        self.items.extend(tracks);
        self.radio.resize(self.items.len(), false);
        let at = (self.pos + 1).min(self.order.len());
        let new_indices: Vec<usize> = (base..base + added).collect();
        self.order.splice(at..at, new_indices);
        true
    }

    /// Position of `item_idx` in the playback order, if that item is queued.
    pub fn index_in_order(&self, item_idx: usize) -> Option<usize> {
        self.order.iter().position(|&i| i == item_idx)
    }

    /// Jumps playback to the queued item `item_idx` (click in the queue panel).
    pub fn jump_to(&mut self, item_idx: usize) -> bool {
        let Some(p) = self.index_in_order(item_idx) else {
            return false;
        };
        if p != self.pos {
            self.history.push(self.pos);
            self.pos = p;
        }
        true
    }

    /// Убирает текущий трек из очереди («Не нравится» в волне) и сообщает,
    /// что делать дальше. `Repeat::One` игнорируется — убранный трек не должен
    /// зазвучать снова. Если впереди остались треки, следующий становится
    /// текущим на той же позиции `pos`; если очередь опустела/кончилась —
    /// для волны `WaveNeedBatch`, для остальных источников `Stop`.
    pub fn remove_current(&mut self) -> NextAction {
        let Some(&item_idx) = self.order.get(self.pos) else {
            return if self.is_wave() {
                NextAction::WaveNeedBatch
            } else {
                NextAction::Stop
            };
        };
        let pos = self.pos;
        self.order.remove(pos);
        // history хранит позиции в order: убираем ссылку на удалённую позицию,
        // позиции после неё сдвигаются на -1.
        self.history.retain(|&p| p != pos);
        for p in self.history.iter_mut() {
            if *p > pos {
                *p -= 1;
            }
        }
        // order хранит индексы в items: удаляем элемент и сдвигаем индексы.
        if item_idx < self.items.len() {
            self.items.remove(item_idx);
        }
        if item_idx < self.radio.len() {
            self.radio.remove(item_idx);
        }
        for i in self.order.iter_mut() {
            if *i > item_idx {
                *i -= 1;
            }
        }
        if self.pos < self.order.len() {
            NextAction::Play(self.order[self.pos])
        } else if self.is_wave() {
            NextAction::WaveNeedBatch
        } else {
            NextAction::Stop
        }
    }
}

pub fn accept_gen(event_gen: u64, active_gen: u64) -> bool {
    event_gen == active_gen
}

/// Request parameters for one rotor (wave) batch.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveReq {
    pub gen: u64,
    pub queue_id: String,
    pub batch_id: Option<String>,
}

/// State of the "Моя волна" station: generation, rotor queue id, batch id and
/// the rolling list of already-heard track ids (persisted by the caller).
#[derive(Clone, Debug)]
pub struct WaveState {
    pub queue_id: String,
    pub batch_id: Option<String>,
    seen: Vec<String>,
    pub gen: u64,
    pub attempts: u8,
}

const WAVE_SEEN_CAP: usize = 3000;

impl WaveState {
    pub fn new(seen: Vec<String>) -> WaveState {
        WaveState { queue_id: String::new(), batch_id: None, seen, gen: 0, attempts: 0 }
    }

    pub fn seen(&self) -> &[String] {
        &self.seen
    }

    /// Starts a new wave session: bumps generation, resets attempts and batch.
    pub fn refresh(&mut self, now_ms: u128) -> WaveReq {
        self.gen = self.gen.wrapping_add(1);
        self.attempts = 0;
        self.queue_id = format!("ymrs{now_ms}-0");
        self.batch_id = None;
        WaveReq { gen: self.gen, queue_id: self.queue_id.clone(), batch_id: None }
    }

    /// Next batch within the same session, starting a new rotor queue id.
    pub fn next_fresh(&mut self, now_ms: u128) -> WaveReq {
        self.attempts = self.attempts.saturating_add(1);
        self.queue_id = format!("ymrs{now_ms}-{}", self.attempts);
        self.batch_id = None;
        WaveReq { gen: self.gen, queue_id: self.queue_id.clone(), batch_id: None }
    }

    /// Retry after an empty collect round: same generation, fresh rook id.
    pub fn refresh_retry(&mut self, now_ms: u128) -> WaveReq {
        self.attempts = 0;
        self.queue_id = format!("ymrs{now_ms}-r0");
        self.batch_id = None;
        WaveReq { gen: self.gen, queue_id: self.queue_id.clone(), batch_id: None }
    }

    /// Filters a received batch: drops known ids and in-batch duplicates,
    /// remembers the fresh ones and keeps `seen` bounded to 3000 ids.
    /// Same as `accept_with(tracks, SeenFilter::Strict, 0)`.
    pub fn accept(&mut self, tracks: Vec<api::Track>) -> Vec<api::Track> {
        self.accept_with(tracks, SeenFilter::Strict, 0)
    }

    /// Filters a batch by `filter`: drops empty ids and in-batch duplicates;
    /// remembers accepted ids in `seen` (bounded to 3000, oldest dropped).
    pub fn accept_with(&mut self, tracks: Vec<api::Track>, filter: SeenFilter, cooldown: usize) -> Vec<api::Track> {
        let mut fresh: Vec<api::Track> = Vec::new();
        let cooldown_start = self.seen.len().saturating_sub(cooldown);
        for t in tracks {
            if t.id.is_empty() {
                continue;
            }
            let blocked = match filter {
                SeenFilter::Strict => self.seen.iter().any(|s| s == &t.id),
                SeenFilter::Cooldown => self.seen[cooldown_start..].iter().any(|s| s == &t.id),
                SeenFilter::Off => false,
            };
            if blocked || fresh.iter().any(|f| f.id == t.id) {
                continue;
            }
            self.seen.push(t.id.clone());
            fresh.push(t);
        }
        if self.seen.len() > WAVE_SEEN_CAP {
            let excess = self.seen.len() - WAVE_SEEN_CAP;
            self.seen.drain(0..excess);
        }
        fresh
    }

    /// Remembers the rotor batch id for the following extend request.
    pub fn remember_batch(&mut self, batch_id: &str) {
        if !batch_id.is_empty() {
            self.batch_id = Some(batch_id.to_string());
        }
    }

    /// Extension of the current session (same queue id and batch id).
    pub fn extend(&self) -> WaveReq {
        WaveReq { gen: self.gen, queue_id: self.queue_id.clone(), batch_id: self.batch_id.clone() }
    }

    pub fn reset_seen(&mut self) {
        self.seen.clear();
    }
}

/// How to filter already heard tracks when accepting a wave batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SeenFilter {
    /// Nothing from `seen` (normal operation).
    #[default]
    Strict,
    /// Nothing from the last `cooldown` entries of `seen` (older repeats allowed).
    Cooldown,
    /// Everything except duplicates within the same batch (repeats allowed).
    Off,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str) -> api::Track {
        api::Track { id: id.into(), title: id.into(), ..Default::default() }
    }
    fn ids(q: &Queue) -> Vec<String> {
        q.items.iter().map(|t| t.id.clone()).collect()
    }
    fn items(n: usize) -> Vec<api::Track> {
        (0..n).map(|i| tr(&format!("t{i}"))).collect()
    }
    fn zero_rng() -> impl FnMut(usize) -> usize {
        |_| 0
    }

    #[test]
    fn next_auto_and_manual() {
        let mut q = Queue::new(items(3), Source::Liked);
        assert_eq!(ids(&q), vec!["t0", "t1", "t2"]);
        assert_eq!(q.current().unwrap().id, "t0");
        assert_eq!(q.next(false), NextAction::Play(1));
        assert_eq!(q.current().unwrap().id, "t1");
        assert_eq!(q.next(true), NextAction::Play(2));
        assert_eq!(q.current().unwrap().id, "t2");
    }

    #[test]
    fn repeat_one_auto_stays_manual_advances() {
        let mut q = Queue::new(items(3), Source::Liked);
        q.set_repeat(Repeat::One);
        q.next(false);
        q.next(false);
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.next(true), NextAction::Play(2));
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.next(false), NextAction::Play(0));
        assert_eq!(q.current().unwrap().id, "t0");
    }

    #[test]
    fn repeat_all_wraps() {
        let mut q = Queue::new(items(3), Source::Liked);
        q.set_repeat(Repeat::All);
        q.next(false);
        q.next(false);
        assert_eq!(q.next(true), NextAction::Play(0));
        assert_eq!(q.current().unwrap().id, "t0");
    }

    #[test]
    fn off_end_stops_wave_needs_batch() {
        let mut liked = Queue::new(items(2), Source::Liked);
        liked.next(false);
        assert_eq!(liked.next(true), NextAction::Stop);
        assert_eq!(liked.current().unwrap().id, "t1");
        let mut wave = Queue::new(items(2), Source::Wave);
        wave.next(false);
        assert_eq!(wave.next(true), NextAction::WaveNeedBatch);
    }

    #[test]
    fn vibe_queue_behaves_like_wave_and_keeps_the_prompt() {
        let mut q = Queue::new(items(2), Source::Vibe("ночной драйв".into()));
        assert!(q.is_wave());
        assert_eq!(q.next(false), NextAction::Play(1));
        assert_eq!(q.next(true), NextAction::WaveNeedBatch);
        assert_eq!(q.source, Source::Vibe("ночной драйв".into()));
        let empty = Queue::new(Vec::new(), Source::Vibe("тихо".into()));
        let mut empty = empty;
        assert_eq!(empty.next(true), NextAction::WaveNeedBatch);
        let mut liked = Queue::new(items(1), Source::Liked);
        assert!(!liked.is_wave());
        assert_eq!(liked.next(true), NextAction::Stop);
    }

    #[test]
    fn prev_walks_history_then_position() {
        let mut q = Queue::new(items(4), Source::Liked);
        q.next(false);
        q.next(false);
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.prev(), Some(1));
        assert_eq!(q.current().unwrap().id, "t1");
        assert_eq!(q.prev(), Some(0));
        assert_eq!(q.current().unwrap().id, "t0");
        assert_eq!(q.prev(), None);
    }

    #[test]
    fn shuffle_keeps_current_first_and_permutes() {
        let mut rng = zero_rng();
        let mut q = Queue::play_context(items(5), 2, Source::Liked, true, &mut rng);
        assert_eq!(q.order[0], 2);
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.order.len(), 5);
        let mut sorted = q.order.clone();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
        assert!(q.shuffle);
        q.set_shuffle(false, &mut rng);
        assert!(!q.shuffle);
        assert_eq!(q.order[0], 2);
        assert_eq!(q.current().unwrap().id, "t2");
        let mut sorted = q.order.clone();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn cycle_repeat_and_planned() {
        let mut q = Queue::new(items(3), Source::Liked);
        assert_eq!(q.repeat, Repeat::Off);
        q.cycle_repeat();
        assert_eq!(q.repeat, Repeat::All);
        q.cycle_repeat();
        assert_eq!(q.repeat, Repeat::One);
        q.cycle_repeat();
        assert_eq!(q.repeat, Repeat::Off);
        assert_eq!(q.planned(2), vec![1, 2]);
        q.set_repeat(Repeat::All);
        q.next(false);
        q.next(false);
        assert_eq!(q.planned(2), vec![0, 1]);
        q.append(vec![tr("t3"), tr("t4")]);
        assert_eq!(q.items.len(), 5);
        assert_eq!(q.order.len(), 5);
        assert_eq!(q.order, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn insert_next_puts_tracks_right_after_current() {
        let mut rng = zero_rng();
        let mut q = Queue::play_context(items(4), 1, Source::Liked, true, &mut rng);
        let cur = q.current().unwrap().id.clone();
        let before: Vec<usize> = q.planned(10);
        assert!(q.insert_next(vec![tr("x"), tr("y")]));
        assert_eq!(q.current().unwrap().id, cur, "current track must not change");
        assert_eq!(q.items.len(), 6);
        assert_eq!(q.order.len(), 6);
        let after = q.planned(10);
        assert_eq!(after[0], 4);
        assert_eq!(after[1], 5);
        assert_eq!(&after[2..], &before[..], "previous upcoming order is preserved");
        // An empty queue just takes the tracks.
        let mut empty = Queue::new(Vec::new(), Source::Feed);
        assert!(empty.insert_next(vec![tr("a")]));
        assert_eq!(empty.current().unwrap().id, "a");
        assert!(!empty.insert_next(Vec::new()));
    }

    #[test]
    fn append_radio_marks_only_wave_tracks() {
        let mut q = Queue::new(items(2), Source::Playlist { owner_uid: "1".into(), kind: 1000 });
        assert_eq!(q.radio, vec![false, false]);
        q.append(vec![tr("n")]);
        q.append_radio(vec![tr("w1"), tr("w2")]);
        assert_eq!(ids(&q), vec!["t0", "t1", "n", "w1", "w2"]);
        assert_eq!(q.radio, vec![false, false, false, true, true]);
        assert!(q.is_radio_item(4));
        assert!(!q.is_radio_item(2));
        assert!(!q.is_radio_item(99));
        assert_eq!(q.radio_count(), 2);
        // Новые элементы добавлены в конец порядка воспроизведения.
        assert_eq!(&q.order[3..], &[3, 4]);
        // «Играть следующим» после волны — не трек волны.
        q.insert_next(vec![tr("next")]);
        let ni = q.items.len() - 1;
        assert!(!q.is_radio_item(ni));
        assert_eq!(q.radio.len(), q.items.len());
        // Обычный append поверх волны остаётся обычным.
        q.append(vec![tr("n2")]);
        assert!(!q.is_radio_item(q.items.len() - 1));
        assert_eq!(q.radio.len(), q.items.len());
        // У волны и вайба флаги всегда false, даже при append_radio.
        for source in [Source::Wave, Source::Vibe("дождь".into())] {
            let mut wave = Queue::new(items(1), source);
            wave.append_radio(vec![tr("w")]);
            assert_eq!(wave.radio, vec![false, false]);
            assert_eq!(wave.radio_count(), 0);
        }
    }

    #[test]
    fn jump_to_moves_position_and_records_history() {
        let mut q = Queue::new(items(4), Source::Liked);
        q.next(false);
        q.next(false);
        assert_eq!(q.current().unwrap().id, "t2");
        assert!(q.jump_to(0));
        assert_eq!(q.current().unwrap().id, "t0");
        assert_eq!(q.prev(), Some(2));
        assert_eq!(q.current().unwrap().id, "t2");
        assert!(!q.jump_to(99));
        assert_eq!(q.index_in_order(3), Some(3));
        assert_eq!(q.pos, 2);
    }

    #[test]
    fn accept_gen_rejects_stale() {
        assert!(!accept_gen(3, 4));
        assert!(accept_gen(4, 4));
    }

    #[test]
    fn wave_refresh_bumps_gen_and_resets() {
        let mut w = WaveState::new(vec!["old".into()]);
        let a = w.refresh(1000);
        assert_eq!(a.gen, 1);
        assert_eq!(a.queue_id, "ymrs1000-0");
        assert!(a.batch_id.is_none());
        w.remember_batch("b1");
        let b = w.refresh(2000);
        assert_eq!(b.gen, 2);
        assert_eq!(b.queue_id, "ymrs2000-0");
        assert!(b.batch_id.is_none());
        assert!(w.seen().iter().any(|s| s == "old"));
    }

    #[test]
    fn wave_next_fresh_increments_attempt() {
        let mut w = WaveState::new(vec![]);
        let a = w.refresh(1000);
        assert_eq!(a.gen, 1);
        let b = w.next_fresh(1000);
        assert_eq!(b.gen, 1);
        assert_eq!(b.queue_id, "ymrs1000-1");
        let c = w.next_fresh(1500);
        assert_eq!(c.queue_id, "ymrs1500-2");
        assert!(c.batch_id.is_none());
    }

    #[test]
    fn wave_accept_filters_seen_dupes_and_caps() {
        let mut w = WaveState::new(vec!["a".into()]);
        let fresh = w.accept(vec![tr("a"), tr("b"), tr("b"), tr("c")]);
        let got: Vec<String> = fresh.iter().map(|t| t.id.clone()).collect();
        assert_eq!(got, vec!["b", "c"]);
        let many: Vec<api::Track> = (0..3005).map(|i| tr(&format!("x{i}"))).collect();
        let fresh = w.accept(many);
        assert_eq!(fresh.len(), 3005);
        assert_eq!(w.seen().len(), 3000);
        assert!(!w.seen().iter().any(|s| s == "b"));
        assert!(w.seen().iter().any(|s| s == "x3004"));
    }

    #[test]
    fn wave_extend_reuses_queue_and_batch() {
        let mut w = WaveState::new(vec![]);
        w.refresh(1000);
        w.remember_batch("batch-7");
        let r = w.extend();
        assert_eq!(r.gen, 1);
        assert_eq!(r.queue_id, "ymrs1000-0");
        assert_eq!(r.batch_id.as_deref(), Some("batch-7"));
        w.remember_batch("");
        let r2 = w.extend();
        assert_eq!(r2.batch_id.as_deref(), Some("batch-7"));
    }

    #[test]
    fn wave_refresh_retry_keeps_gen() {
        let mut w = WaveState::new(vec![]);
        let g = w.refresh(1000).gen;
        w.next_fresh(1000);
        w.reset_seen();
        assert!(w.seen().is_empty());
        let r = w.refresh_retry(1200);
        assert_eq!(r.gen, g);
        assert_eq!(r.queue_id, "ymrs1200-r0");
        assert!(r.batch_id.is_none());
    }

    #[test]
    fn stale_wave_gen_is_rejected() {
        let mut w = WaveState::new(vec![]);
        let g1 = w.refresh(1000).gen;
        let g2 = w.refresh(2000).gen;
        assert!(!accept_gen(g1, g2));
        assert!(accept_gen(g2, w.gen));
    }

    fn wave_ids(list: &[&str]) -> Vec<api::Track> {
        list.iter().map(|s| tr(s)).collect()
    }

    fn wave_got(tracks: &[api::Track]) -> Vec<String> {
        tracks.iter().map(|t| t.id.clone()).collect()
    }

    #[test]
    fn accept_with_strict_cooldown_off() {
        let seen: Vec<String> = (0..100).map(|i| format!("t{i}")).collect();
        let batch = || wave_ids(&["t0", "t49", "t50", "t51", "t99", "new", "new"]);

        let mut w = WaveState::new(seen.clone());
        assert_eq!(wave_got(&w.accept_with(batch(), SeenFilter::Strict, 50)), vec!["new"]);

        let mut w = WaveState::new(seen.clone());
        assert_eq!(wave_got(&w.accept_with(batch(), SeenFilter::Cooldown, 50)), vec!["t0", "t49", "new"]);

        let mut w = WaveState::new(seen);
        assert_eq!(
            wave_got(&w.accept_with(batch(), SeenFilter::Off, 50)),
            vec!["t0", "t49", "t50", "t51", "t99", "new"]
        );
    }

    #[test]
    fn cooldown_window_slides_with_accepted() {
        let seen: Vec<String> = (0..100).map(|i| format!("t{i}")).collect();
        let mut w = WaveState::new(seen);
        let _ = w.accept_with(wave_ids(&["t0", "t49", "new"]), SeenFilter::Cooldown, 50);
        let next = w.accept_with(wave_ids(&["t0", "t48", "t52", "t53", "x"]), SeenFilter::Cooldown, 50);
        assert_eq!(wave_got(&next), vec!["t48", "t52", "x"]);
    }

    #[test]
    fn off_filter_dedupes_one_batch() {
        let mut w = WaveState::new(vec![]);
        let fresh = w.accept_with(wave_ids(&["a", "a", "a", "a", "a"]), SeenFilter::Off, 50);
        assert_eq!(wave_got(&fresh), vec!["a"]);
    }

    #[test]
    fn remove_current_middle_plays_next() {
        let mut q = Queue::new(items(4), Source::Wave);
        assert_eq!(q.next(true), NextAction::Play(1));
        assert_eq!(q.current().unwrap().id, "t1");
        let act = q.remove_current();
        assert_eq!(act, NextAction::Play(1));
        assert_eq!(q.items.len(), 3);
        assert_eq!(q.radio.len(), 3);
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.items[1].id, "t2");
        assert_eq!(q.next(true), NextAction::Play(2));
        assert_eq!(q.current().unwrap().id, "t3");
    }

    #[test]
    fn remove_current_last_wave_needs_batch() {
        let mut q = Queue::new(items(2), Source::Wave);
        assert_eq!(q.next(true), NextAction::Play(1));
        assert_eq!(q.remove_current(), NextAction::WaveNeedBatch);
        assert!(q.current().is_none());
        assert_eq!(q.items.len(), 1);
        q.append(vec![tr("c")]);
        assert_eq!(q.current_item_index(), Some(1));
        assert_eq!(q.current().unwrap().id, "c");
    }

    #[test]
    fn remove_current_last_other_source_stops() {
        let mut q = Queue::new(items(2), Source::Playlist { owner_uid: "1".into(), kind: 2 });
        assert_eq!(q.next(true), NextAction::Play(1));
        assert_eq!(q.remove_current(), NextAction::Stop);
        assert!(q.current().is_none());
    }

    #[test]
    fn remove_current_single_track_wave_needs_batch() {
        let mut q = Queue::new(items(1), Source::Wave);
        assert_eq!(q.remove_current(), NextAction::WaveNeedBatch);
        assert!(q.order.is_empty());
        q.append(vec![tr("c")]);
        assert_eq!(q.current_item_index(), Some(0));
        assert_eq!(q.current().unwrap().id, "c");
    }

    #[test]
    fn remove_current_empty_queue() {
        let mut wave = Queue::new(vec![], Source::Wave);
        assert_eq!(wave.remove_current(), NextAction::WaveNeedBatch);
        let mut pl = Queue::new(vec![], Source::Liked);
        assert_eq!(pl.remove_current(), NextAction::Stop);
    }

    #[test]
    fn remove_current_ignores_repeat_one() {
        let mut q = Queue::new(items(2), Source::Wave);
        q.set_repeat(Repeat::One);
        assert_eq!(q.remove_current(), NextAction::Play(0));
        assert_eq!(q.current().unwrap().id, "t1");
    }

    #[test]
    fn remove_current_fixes_history() {
        let mut q = Queue::new(items(3), Source::Wave);
        assert_eq!(q.next(true), NextAction::Play(1));
        assert_eq!(q.next(true), NextAction::Play(2));
        assert_eq!(q.prev(), Some(1));
        assert_eq!(q.current().unwrap().id, "t1");
        assert_eq!(q.remove_current(), NextAction::Play(1));
        assert_eq!(q.current().unwrap().id, "t2");
        assert_eq!(q.history, vec![0]);
        assert_eq!(q.prev(), Some(0));
        assert_eq!(q.current().unwrap().id, "t0");
    }

    #[test]
    fn remove_current_fixes_order_indices_after_item_removed() {
        let mut q = Queue::new(items(5), Source::Wave);
        q.set_shuffle(true, &mut zero_rng());
        assert_eq!(q.next(true), NextAction::Play(2));
        assert_eq!(q.next(true), NextAction::Play(3));
        let act = q.remove_current();
        let idx = match act {
            NextAction::Play(i) => i,
            other => panic!("unexpected {other:?}"),
        };
        assert!(idx < q.items.len());
        assert_eq!(q.items[idx].id, q.current().unwrap().id);
        assert_eq!(q.items.len(), 4);
        let mut seen: Vec<usize> = q.order.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, vec![0, 1, 2, 3]);
        assert!(q.order.iter().all(|&i| i < q.items.len()));
        assert!(q.history.iter().all(|&p| p < q.order.len()));
    }

    #[test]
    fn remove_current_keeps_radio_flags() {
        let mut q = Queue::new(items(2), Source::Playlist { owner_uid: "1".into(), kind: 2 });
        q.append_radio(vec![tr("c")]);
        assert_eq!(q.radio, vec![false, false, true]);
        assert_eq!(q.remove_current(), NextAction::Play(0));
        assert_eq!(q.current().unwrap().id, "t1");
        assert_eq!(q.radio, vec![false, true]);
        assert_eq!(q.items.len(), 2);
    }
}
