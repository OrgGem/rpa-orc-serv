use orchestrator_core::{JobPriority, JobState, StopStrategy};
use serde::Deserialize;

#[derive(Deserialize)]
struct Reference {
    states: Vec<StateCase>,
    priorities: Vec<PriorityCase>,
}

#[derive(Deserialize)]
struct StateCase {
    state: JobState,
    number: i32,
    flags: [bool; 5],
    stop: Vec<StopCase>,
}

#[derive(Deserialize)]
struct StopCase {
    strategy: StopStrategy,
    force: bool,
    fault: bool,
    next: Option<JobState>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PriorityCase {
    value: Option<i32>,
    priority: JobPriority,
    default_value: i32,
}

#[test]
fn matches_installed_job_and_priority_assemblies() {
    let reference: Reference = serde_json::from_str(include_str!("reference-23.4.json")).unwrap();
    assert_eq!(reference.states.len(), JobState::ALL.len());
    for case in reference.states {
        let s = case.state;
        assert_eq!(s as i32, case.number);
        assert_eq!(
            [
                s.is_canceling(),
                s.is_executing(),
                s.is_final(),
                s.is_runnable(),
                s.is_uncompleted()
            ],
            case.flags,
            "{s:?}"
        );
        assert_eq!(case.stop.len(), 8);
        for stop in case.stop {
            assert_eq!(stop.strategy.can_stop(s, stop.force), stop.next.is_some());
            assert_eq!(
                stop.strategy.next_state(s, stop.force, stop.fault),
                stop.next,
                "{s:?} {:?} force={} fault={}",
                stop.strategy,
                stop.force,
                stop.fault
            );
        }
    }
    for case in reference.priorities {
        assert_eq!(JobPriority::from_specific_value(case.value), case.priority);
        assert_eq!(case.priority.specific_value(), case.default_value);
    }
}
