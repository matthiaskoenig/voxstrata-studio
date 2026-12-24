//! Something looked for away from the window's thread, for one question at a time.

use crate::reads::Reads;

/// Something looked for away from the window's thread: what was asked, and the answer.
pub(super) struct Lookup<K, T> {
    pub(super) asked: Option<K>,
    pub(super) found: Option<Result<T, String>>,
    pub(super) reads: Reads<(K, Result<T, String>)>,
}

impl<K, T: Send + 'static> Default for Lookup<K, T>
where
    K: Send + 'static,
{
    fn default() -> Self {
        Lookup {
            asked: None,
            found: None,
            reads: Reads::default(),
        }
    }
}

impl<K: Clone + PartialEq + Send + 'static, T: Send + 'static> Lookup<K, T> {
    /// The answer, where it is one to `of`.
    pub(super) fn of(&self, of: Option<&K>) -> Option<&Result<T, String>> {
        self.found.as_ref().filter(|_| self.asked.as_ref() == of)
    }

    /// Takes the answer to what was asked last.
    pub(super) fn follow(&mut self) {
        for (of, found) in self.reads.take() {
            if self.asked.as_ref() == Some(&of) {
                self.found = Some(found);
            }
        }
        if let Some(why) = self.reads.panics().pop() {
            self.found = Some(Err(format!("Studio failed while it looked: {why}.")));
        }
    }

    /// Looks for `of` with `look`, unless that is known or being looked for. One that was not
    /// found is looked for `again`.
    pub(super) fn ask(
        &mut self,
        ctx: &egui::Context,
        of: K,
        again: bool,
        look: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let failed = matches!(self.found, Some(Err(_)));
        if self.asked.as_ref() == Some(&of) && !(again && failed) {
            return;
        }
        self.asked = Some(of.clone());
        self.found = None;
        let ctx = ctx.clone();
        self.reads.spawn(async move {
            let found = look();
            ctx.request_repaint();
            (of, found)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_one_to_its_question_alone() {
        let ctx = egui::Context::default();
        let mut lookup = Lookup::<u8, u8>::default();
        lookup.ask(&ctx, 1, false, || Ok(7));
        assert_eq!(lookup.of(Some(&1)), None);
        while lookup.reads.in_flight() > 0 {
            lookup.follow();
        }
        assert_eq!(lookup.of(Some(&1)), Some(&Ok(7)));
        assert_eq!((lookup.of(Some(&2)), lookup.of(None)), (None, None));
    }
}
