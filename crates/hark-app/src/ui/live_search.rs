//! The page's half of a background search: which question is on its way, and
//! when to ask again. Shared by History and Meetings.

use crate::storage::search::{Progress, Ticket};

/// `K` is the question (the query, and how many rows of it); `T` the answer.
pub struct LiveSearch<K, T> {
    /// (question, write generation) last asked, whether or not answered.
    asked: Option<(K, u64)>,
    ticket: Option<Ticket<T>>,
}

/// An answer that arrived.
pub struct Landed<T> {
    pub result: Result<T, String>,
    /// The write generation it was asked at: later writes may be missing.
    pub generation: u64,
}

impl<K: PartialEq, T> LiveSearch<K, T> {
    pub fn new() -> Self {
        LiveSearch {
            asked: None,
            ticket: None,
        }
    }

    /// An answer to the current question is still on its way.
    pub fn searching(&self) -> bool {
        self.ticket.is_some()
    }

    /// Forget the question and stop any scan for it (the box was cleared).
    pub fn stop(&mut self) {
        *self = Self::new();
    }

    /// Collect a finished answer and ask whatever needs asking.
    ///
    /// A new question replaces the one in flight. A new write generation does
    /// not: a live meeting writes faster than a big database can be searched,
    /// and dropping the scan on every write would mean never showing an
    /// answer. It is let finish, and then one more search covers however many
    /// writes landed meanwhile.
    pub fn poll(
        &mut self,
        question: K,
        generation: u64,
        ask: impl FnOnce(&K) -> Ticket<T>,
    ) -> Option<Landed<T>> {
        if self.asked.as_ref().is_some_and(|(k, _)| *k != question) {
            self.stop();
        }
        let mut landed = None;
        if let (Some(ticket), Some((_, asked_at))) = (&self.ticket, &self.asked) {
            match ticket.poll() {
                Progress::Searching => {}
                Progress::Done(result) => {
                    landed = Some(Landed {
                        result,
                        generation: *asked_at,
                    });
                    self.ticket = None;
                }
                Progress::Superseded => self.stop(),
            }
        }
        // `asked` is kept after a failure too, so a broken search is retried by
        // the next write or edit and not on every frame.
        let current = matches!(&self.asked, Some((_, at)) if *at == generation);
        if self.ticket.is_none() && !current {
            self.ticket = Some(ask(&question));
            self.asked = Some((question, generation));
        }
        landed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_store::StoreError;
    use std::cell::Cell;

    #[test]
    fn a_storm_of_writes_neither_starves_the_answer_nor_piles_up_searches() {
        let mut live = LiveSearch::<&str, u32>::new();
        let asked = Cell::new(0);
        let mut replies = Vec::new();
        for generation in 0..100 {
            let landed = live.poll("budget", generation, |_| {
                asked.set(asked.get() + 1);
                let (ticket, reply) = Ticket::by_hand();
                replies.push(reply);
                ticket
            });
            assert!(landed.is_none());
        }
        assert_eq!(asked.get(), 1, "one search in flight, whatever is written");

        replies[0].send(Ok(7)).expect("the ticket is still held");
        let (again, _reply) = Ticket::by_hand();
        let landed = live.poll("budget", 100, |_| again).expect("answer");
        assert!(matches!(landed.result, Ok(7)));
        assert_eq!(landed.generation, 0, "it may lack every write since");
        assert!(live.searching(), "one more search covers all 100 writes");
    }

    #[test]
    fn a_new_question_drops_the_answer_to_the_old_one() {
        let mut live = LiveSearch::<&str, u32>::new();
        let (first, first_reply) = Ticket::by_hand();
        live.poll("bud", 0, |_| first);
        first_reply.send(Ok(1)).expect("held");
        let (second, second_reply) = Ticket::by_hand();
        assert!(live.poll("budget", 0, |_| second).is_none());
        second_reply.send(Ok(2)).expect("held");
        let landed = live
            .poll("budget", 0, |_| unreachable!("already asked"))
            .expect("answer");
        assert!(matches!(landed.result, Ok(2)));
        assert!(!live.searching());
    }

    #[test]
    fn a_superseded_search_is_asked_again_and_a_failed_one_is_not() {
        let mut live = LiveSearch::<&str, u32>::new();
        let (first, reply) = Ticket::by_hand();
        live.poll("budget", 0, |_| first);
        reply.send(Err(StoreError::Cancelled)).expect("held");
        let (second, reply) = Ticket::by_hand();
        assert!(live.poll("budget", 0, |_| second).is_none());
        assert!(live.searching());

        reply
            .send(Err(StoreError::EncryptedWithoutKey))
            .expect("held");
        let landed = live.poll("budget", 0, |_| unreachable!("retried every frame"));
        assert!(landed.expect("answer").result.is_err());
        assert!(live
            .poll("budget", 0, |_| unreachable!("retried every frame"))
            .is_none());
        let (third, _reply) = Ticket::by_hand();
        live.poll("budget", 1, |_| third);
        assert!(live.searching(), "the next write retries");
    }
}
