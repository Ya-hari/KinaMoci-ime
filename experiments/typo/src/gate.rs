//! やり方 C の「次も使うか」: 補正ごとの、採用・却下の回数で決める。確定直後の Backspace は、取り消し。

use std::collections::HashMap;

#[derive(Default)]
pub struct Gate {
    /// (下書き, 補正) → (採用, 却下)
    counts: HashMap<(String, String), (u32, u32)>,
    /// 直前に採用した補正
    last: Option<(String, String)>,
}

impl Gate {
    /// 却下が採用より 2 回多くなったら、使わない。
    pub fn allows(&self, draft: &str, fixed: &str) -> bool {
        self.counts
            .get(&(draft.to_string(), fixed.to_string()))
            .is_none_or(|&(yes, no)| no < yes + 2)
    }

    pub fn record(&mut self, draft: &str, fixed: &str, accepted: bool) {
        let key = (draft.to_string(), fixed.to_string());
        let counts = self.counts.entry(key.clone()).or_default();
        if accepted {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
        self.last = accepted.then_some(key);
    }

    /// 確定した直後の Backspace。直前の採用を取り消し、却下として数える。
    pub fn undo(&mut self) {
        if let Some(counts) = self.last.take().and_then(|k| self.counts.get_mut(&k)) {
            counts.0 = counts.0.saturating_sub(1);
            counts.1 += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_corrections_stop_and_backspace_undoes() {
        let mut g = Gate::default();
        assert!(g.allows("a", "b"));
        g.record("a", "b", false);
        assert!(g.allows("a", "b"));
        g.record("a", "b", true);
        g.undo();
        assert!(!g.allows("a", "b"));
    }
}
