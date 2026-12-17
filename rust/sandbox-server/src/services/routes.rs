use std::collections::HashMap;
use std::io;

use dvm_api::{
    SandboxAnswer, SandboxAnswerKind as Answer, SandboxRequest, SandboxRequestAction as Action,
};

use crate::transport::Answers;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Server(usize),
    Stop(usize),
    Ignore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Starting,
    Running,
    Draining,
    Write,
    Read,
    Stop,
}

pub(super) struct Routes {
    services: HashMap<String, usize>,
    active: HashMap<u64, (usize, Pending)>,
    last_id: Option<u64>,
}

impl Routes {
    pub(super) fn new(names: Vec<String>) -> io::Result<Self> {
        let mut services = HashMap::new();
        if names.is_empty() {
            return Err(io::Error::other("a service session needs a main service"));
        }
        for (index, name) in names.into_iter().enumerate() {
            if name.is_empty() || services.insert(name, index).is_some() {
                return Err(io::Error::other("expected distinct service names"));
            }
        }
        Ok(Self {
            services,
            active: HashMap::new(),
            last_id: None,
        })
    }

    fn lookup(&self, name: &str) -> Result<usize, String> {
        self.services
            .get(name)
            .copied()
            .ok_or_else(|| format!("unknown service {name:?}"))
    }

    pub(super) fn request(&mut self, request: &mut SandboxRequest) -> Result<Destination, String> {
        let id = request.id;
        let target = request
            .service
            .take()
            .as_deref()
            .map(|name| self.lookup(name))
            .transpose()?;
        let continuing = match request.action {
            Action::Stdin(_) | Action::Signal(_) => Some(Pending::Running),
            Action::Write(_) if self.active.contains_key(&id) => Some(Pending::Write),
            _ => None,
        };
        if let Some(expected) = continuing {
            if let Some(&(owner, kind)) = self.active.get(&id)
                && (kind == expected || (kind == Pending::Starting && expected == Pending::Running))
            {
                if target.is_some_and(|slot| slot != owner) {
                    return Err("request changed service".into());
                }
                return Ok(Destination::Server(owner));
            }
            if self.last_id.is_some_and(|last| id <= last) && expected == Pending::Running {
                return Ok(Destination::Ignore);
            }
            return Err("id has never run".into());
        }
        if let Some(last) = self.last_id
            && id <= last
        {
            return Err(format!("id must be greater than {last}"));
        }
        self.last_id = Some(id);
        let slot = target.unwrap_or(0);
        let kind = match &request.action {
            Action::Stop {} => Pending::Stop,
            Action::Run(_) => Pending::Starting,
            Action::Read(_) => Pending::Read,
            Action::Write(_) => Pending::Write,
            Action::Stdin(_) | Action::Signal(_) => unreachable!(),
        };
        self.active.insert(id, (slot, kind));
        Ok(if kind == Pending::Stop {
            Destination::Stop(slot)
        } else {
            Destination::Server(slot)
        })
    }

    pub(super) fn refused(
        &mut self,
        request: &SandboxRequest,
        reason: impl std::fmt::Display,
        answers: &mut Answers,
    ) {
        // After the service stops, its final replies can still be in the pipe.
        if matches!(request.action, Action::Stdin(_) | Action::Signal(_)) {
            return;
        }
        self.active.remove(&request.id);
        answers.error(Some(request.id), reason);
    }

    pub(super) fn forward(&mut self, slot: usize, answer: &SandboxAnswer) -> bool {
        let Some(id) = answer.id else { return false };
        let Some((owner, kind)) = self.active.get_mut(&id) else {
            return false;
        };
        if *owner != slot || *kind == Pending::Stop {
            return false;
        }
        match (*kind, &answer.answer) {
            (Pending::Starting, Answer::Started(_)) => {
                *kind = Pending::Running;
                return true;
            }
            (
                Pending::Running | Pending::Draining,
                Answer::Stdout(_) | Answer::Stderr(_) | Answer::Error(_),
            )
            | (Pending::Read, Answer::Data(_)) => return true,
            (Pending::Running, Answer::Exited(_)) => {
                *kind = Pending::Draining;
                return true;
            }
            (Pending::Draining, Answer::End(_)) => {
                self.active.remove(&id);
                return false;
            }
            (Pending::Read, Answer::End(_))
            | (Pending::Write, Answer::Written(_))
            | (_, Answer::Error(_)) => {}
            _ => return false,
        }
        self.active.remove(&id);
        true
    }

    pub(super) fn closed(&mut self, slot: usize, stopped: bool, answers: &mut Answers) {
        let mut ids: Vec<_> = self
            .active
            .iter()
            .filter(|&(_, &(service, kind))| service == slot && (stopped || kind != Pending::Stop))
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            match self.active.remove(&id).unwrap().1 {
                Pending::Draining => {}
                Pending::Running => answers.push(
                    Some(id),
                    Answer::Aborted("service command channel closed".into()),
                ),
                Pending::Stop => answers.push(Some(id), Answer::End(true)),
                _ => answers.error(Some(id), "service command channel closed"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn route(routes: &mut Routes, value: Value) -> Result<Destination, String> {
        let mut request = serde_json::from_value(value).unwrap();
        let dest = routes.request(&mut request)?;
        assert!(request.service.is_none());
        Ok(dest)
    }

    fn reply(routes: &mut Routes, slot: usize, value: Value) -> bool {
        routes.forward(slot, &serde_json::from_value(value).unwrap())
    }

    fn routes() -> Routes {
        Routes::new(vec!["web".into(), "peer".into()]).unwrap()
    }

    #[test]
    fn continuations_follow_the_service_that_owns_the_operation() {
        let mut r = routes();
        assert_eq!(
            route(
                &mut r,
                json!({"id":1, "service":"peer", "run":{"argv":["cat"]}})
            ),
            Ok(Destination::Server(1))
        );
        assert_eq!(
            route(&mut r, json!({"id":2, "read":{"path":"/out"}})),
            Ok(Destination::Server(0))
        );
        assert_eq!(
            route(&mut r, json!({"id":1, "stdin":{"close":true}})),
            Ok(Destination::Server(1))
        );
        assert!(route(&mut r, json!({"id":1, "service":"web", "signal":15})).is_err());
        assert_eq!(
            route(&mut r, json!({"id":1, "signal":15})),
            Ok(Destination::Server(1))
        );
        assert!(reply(
            &mut r,
            1,
            json!({"id":1,"started":{"pid":5,"argv":["cat"]}})
        ));
        assert!(reply(&mut r, 1, json!({"id":1,"error":"stdin is closing"})));
        assert!(reply(&mut r, 1, json!({"id":1,"stdout":true})));
        assert!(!reply(&mut r, 0, json!({"id":1, "exited":{"code":0}})));
        assert!(reply(&mut r, 1, json!({"id":1, "exited":{"code":0}})));
        assert_eq!(
            route(&mut r, json!({"id":1, "signal":15})),
            Ok(Destination::Ignore)
        );
        assert!(reply(&mut r, 1, json!({"id":1, "stdout":true})));
        assert!(!reply(&mut r, 1, json!({"id":1, "end":true})));
        assert!(!reply(&mut r, 1, json!({"id":1, "stdout":true})));
        assert!(reply(&mut r, 0, json!({"id":2, "end":true})));
        assert!(r.active.is_empty());
    }

    #[test]
    fn only_the_supervisor_can_answer_a_stop_even_after_a_pipe_closes() {
        let mut r = routes();
        route(
            &mut r,
            json!({"id":4,"service":"web","read":{"path":"/etc/hosts"}}),
        )
        .unwrap();
        route(
            &mut r,
            json!({"id":5,"service":"peer","write":{"path":"/tmp/file"}}),
        )
        .unwrap();
        assert_eq!(
            route(&mut r, json!({"id":6,"service":"peer","stop":{}})),
            Ok(Destination::Stop(1))
        );
        for slot in [0, 1] {
            assert!(!reply(&mut r, slot, json!({"id":6,"end":true})));
            assert!(!reply(&mut r, slot, json!({"id":6,"error":"forged"})));
        }
        assert_eq!(
            route(
                &mut r,
                json!({"id":5,"write":{"path":"/tmp/file","last":true}})
            ),
            Ok(Destination::Server(1))
        );
        assert!(
            route(
                &mut r,
                json!({"id":5,"service":"web","write":{"path":"/tmp/file"}})
            )
            .is_err()
        );
        let mut answers = Answers::default();
        r.closed(1, false, &mut answers);
        assert_eq!(r.active.len(), 2);
        r.closed(1, true, &mut answers);
        assert!(reply(&mut r, 0, json!({"id":4,"end":true})));
        assert!(r.active.is_empty());
        assert!(route(&mut r, json!({"id":6,"read":{"path":"/tmp/file"}})).is_err());
        assert!(
            route(
                &mut r,
                json!({"id":7,"service":"missing","read":{"path":"/tmp/file"}})
            )
            .is_err()
        );
    }
}
