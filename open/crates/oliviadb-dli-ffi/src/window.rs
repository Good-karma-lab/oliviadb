// SPDX-License-Identifier: Apache-2.0
//! How many calls a client asks a server to run ahead (spec/dli-programs.md 3.6), per program
//! and PCB. Two windows are kept for each PCB: the one of a sequential walk (GN, GNP, GHN,
//! GHNP) and the one of a database record read after a GU (the unqualified GNPs under the
//! segment it found).
//!
//! A window starts small and grows while the program takes every result of a read-ahead
//! (doubling, after a streak of such read-aheads that is longer the more often the program
//! stopped early); it shrinks to what the program took when it leaves results unused. So a
//! short walk over-fetches little and a long sweep reaches the largest window within a few
//! round trips.

/// The first window of a walk.
pub const WALK_START: u16 = 4;
/// The first window of a record read after a GU.
pub const RECORD_START: u16 = 16;
/// The largest window a client asks for (the server runs at most 1024).
pub const WINDOW_MAX: u16 = 1024;
/// The streak of fully used read-aheads that is asked for at most before a window grows.
const NEED_MAX: u8 = 8;

/// One window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    ask: u16,
    /// Read-aheads used in full in a row.
    streak: u8,
    /// How many of them a growth takes: 1 until the program stops early, then more.
    need: u8,
    /// The window grew and was not used in full yet: a stop right after it counts against
    /// growing, a full use for it.
    grown: bool,
}

impl Window {
    pub const fn new(start: u16) -> Window {
        Window { ask: start, streak: 0, need: 1, grown: false }
    }

    /// The calls to ask the server to run ahead.
    pub fn ask(&self) -> u16 {
        self.ask
    }

    /// The program was given every result of a read-ahead that stopped where the server chose
    /// (not at the end of the data): grow once the streak is long enough.
    pub fn used_in_full(&mut self, max: u16) {
        if self.grown {
            // The larger window was used in full too: growing was right.
            self.grown = false;
            self.need = (self.need / 2).max(1);
        }
        self.streak = self.streak.saturating_add(1);
        if self.streak >= self.need {
            self.streak = 0;
            let to = self.ask.saturating_mul(2).min(max);
            self.grown = to > self.ask;
            self.ask = to;
        }
    }

    /// The program left results of a read-ahead unused after `run` calls of this walk (the
    /// first call of the read-ahead included): the next window is the calls it made after the
    /// first, and growing again waits for a longer streak.
    pub fn stopped_early(&mut self, run: u32) {
        self.ask = (run.saturating_sub(1)).clamp(1, u32::from(WINDOW_MAX)) as u16;
        self.streak = 0;
        self.grown = false;
        self.need = (self.need.saturating_mul(2)).min(NEED_MAX);
    }

    /// The window is at least `n` (a walk that goes on where a record's read-ahead ended).
    pub fn raise_to(&mut self, n: u16) {
        self.ask = self.ask.max(n.min(WINDOW_MAX));
    }

    /// The program was given every result of a read-ahead that ended with the data (GB or GE,
    /// Messages and Codes, Volume 4, GC19-4243-03, "GB" and "GE"): nothing was left over,
    /// nothing more could have been given.
    pub fn ended_with_data(&mut self, got: u16) {
        self.streak = 0;
        self.grown = false;
        if got > self.ask {
            self.ask = got;
        }
        // A walk that ends where the data does is no reason to distrust the window.
        self.need = self.need.saturating_sub(1).max(1);
    }
}

/// The windows of one PCB.
#[derive(Debug, Clone, Copy)]
pub struct PcbWindows {
    pub walk: Window,
    pub record: Window,
    /// Calls of the walk the program is on (a GN, GNP, GHN or GHNP on this PCB right after
    /// the one before).
    pub run: u32,
    /// The program was seen to read a segment's dependents after a GU on this PCB.
    pub gu_gnp: bool,
}

impl Default for PcbWindows {
    fn default() -> PcbWindows {
        PcbWindows { walk: Window::new(WALK_START), record: Window::new(RECORD_START), run: 0, gu_gnp: false }
    }
}

/// The windows of a program, by PCB number (1 for the first database PCB).
#[derive(Debug, Default)]
pub struct Windows(std::collections::HashMap<usize, PcbWindows>);

impl Windows {
    pub fn pcb(&mut self, pcb: usize) -> &mut PcbWindows {
        self.0.entry(pcb).or_default()
    }

    /// The calls to ask for on a walk of PCB `pcb`.
    pub fn walk_ask(&self, pcb: usize) -> u16 {
        self.0.get(&pcb).map_or(WALK_START, |w| w.walk.ask())
    }

    /// The calls to ask for after a GU on PCB `pcb`.
    pub fn record_ask(&self, pcb: usize) -> u16 {
        self.0.get(&pcb).map_or(RECORD_START, |w| w.record.ask())
    }

    /// The PCB's windows if the program has used it.
    pub fn peek(&self, pcb: usize) -> Option<&PcbWindows> {
        self.0.get(&pcb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that makes `calls` sequential calls and then does something else. The client
    /// follows the library's protocol: a call that is not served from a read-ahead is a round
    /// trip that asks for `ask` calls ahead (fewer come back when the data ends). Returns
    /// (round trips, results run ahead and not used, the largest window asked).
    fn walk(w: &mut Window, calls: u32, data_ends: bool) -> (u32, u32, u16) {
        let (mut trips, mut unused, mut peak) = (0, 0, 0);
        let mut done = 0u32; // calls made in this walk
        while done < calls {
            trips += 1;
            done += 1;
            peak = peak.max(w.ask());
            let ask = u32::from(w.ask());
            let got = if data_ends { ask.min(calls - done) } else { ask };
            let take = got.min(calls - done);
            done += take;
            if take == got {
                if data_ends && got < ask {
                    w.ended_with_data(got as u16);
                } else {
                    w.used_in_full(WINDOW_MAX);
                }
            } else {
                unused += got - take;
                w.stopped_early(done);
            }
        }
        (trips, unused, peak)
    }

    #[test]
    fn a_long_sweep_reaches_the_largest_window_in_a_few_round_trips() {
        let mut w = Window::new(WALK_START);
        let (trips, _, peak) = walk(&mut w, 200_000, false);
        assert_eq!(peak, WINDOW_MAX);
        // 4 -> 1024 takes 8 doublings; then 1025 calls a trip.
        assert!(trips < 200_000 / 1025 + 12, "{trips} round trips");
    }

    #[test]
    fn short_walks_over_fetch_little() {
        // 100 walks of 10 calls (the program stops after the 10th; the data goes on).
        let mut w = Window::new(WALK_START);
        let (mut unused, mut trips) = (0, 0);
        for _ in 0..100 {
            let (t, u, _) = walk(&mut w, 10, false);
            unused += u;
            trips += t;
        }
        // A fixed window of 1024 leaves 1000+ unused per walk (100,000+).
        assert!(unused < 100 * 2, "{unused} results run ahead and unused");
        assert!(trips < 100 * 2, "{trips} round trips for 1000 calls");
    }

    #[test]
    fn a_walk_of_one_call_asks_for_almost_nothing() {
        let mut w = Window::new(WALK_START);
        let mut unused = 0;
        for _ in 0..50 {
            unused += walk(&mut w, 1, false).1;
        }
        assert!(unused <= 4 + 50, "{unused}");
        assert_eq!(w.ask(), 1);
    }

    #[test]
    fn a_window_that_shrank_grows_again_for_a_long_sweep() {
        let mut w = Window::new(WALK_START);
        for _ in 0..10 {
            walk(&mut w, 3, false);
        }
        assert!(w.ask() <= 4);
        let (trips, _, peak) = walk(&mut w, 100_000, false);
        assert_eq!(peak, WINDOW_MAX);
        assert!(trips < 100_000 / 1025 + 60, "{trips} round trips");
    }

    #[test]
    fn a_walk_to_the_end_of_the_data_does_not_shrink_the_window() {
        let mut w = Window::new(WALK_START);
        for _ in 0..5 {
            walk(&mut w, 100, true);
        }
        assert!(w.ask() >= 64, "{}", w.ask());
    }

    #[test]
    fn walks_of_changing_length_follow_the_last_one() {
        let mut w = Window::new(WALK_START);
        walk(&mut w, 500, false);
        let (_, unused, _) = walk(&mut w, 20, false);
        // The first short walk after a long sweep over-fetches (the sweep's window), the
        // next ones do not.
        assert!(unused > 0);
        let mut total = 0;
        for _ in 0..4 {
            total += walk(&mut w, 20, false).1;
        }
        assert!(total <= 19, "{total}");
    }

    #[test]
    fn windows_are_kept_apart_by_pcb_and_kind() {
        let mut ws = Windows::default();
        ws.pcb(1).walk.stopped_early(3);
        ws.pcb(1).record.used_in_full(WINDOW_MAX);
        assert_eq!(ws.walk_ask(1), 2);
        assert_eq!(ws.walk_ask(2), WALK_START);
        assert_eq!(ws.record_ask(2), RECORD_START);
        assert_eq!(ws.record_ask(1), RECORD_START * 2);
        assert!(ws.peek(3).is_none());
    }
}
