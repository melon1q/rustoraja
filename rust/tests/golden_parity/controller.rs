use beatoraja::input::controller::{ControllerEventQueue, Poll};

use super::{b, replay};

#[test]
fn controller() {
    let mut queue = ControllerEventQueue::new();
    let mut states = [false; 32];
    let mut times = [i64::MIN; 32];
    replay(
        "controller",
        include_str!("../golden/controller.txt"),
        |line| {
            Some(match line.name {
                "offer" => {
                    queue.offer(line.arg(0), line.flag(1));
                    b(queue.is_overflowed()).to_string()
                }
                "ready" => {
                    let (button, now) = (line.arg::<usize>(0), line.arg(1));
                    let state = states[button];
                    match queue.poll_ready(button, state, now, times[button], line.arg(2)) {
                        Poll::Empty => "-1".into(),
                        Poll::Deferred => "-2".into(),
                        Poll::Changed(pressed) => {
                            states[button] = pressed;
                            times[button] = now;
                            b(pressed).to_string()
                        }
                    }
                }
                "next" => {
                    let now = line.arg(0);
                    match queue.poll_next(&states, &times, now, line.arg(1)) {
                        None => "-1".into(),
                        Some(edge) => {
                            states[edge.button] = edge.pressed;
                            times[edge.button] = now;
                            (edge.button * 2 + usize::from(edge.pressed)).to_string()
                        }
                    }
                }
                "deferred" => queue
                    .deferred_count(&states, &times, line.arg(0), line.arg(1))
                    .to_string(),
                name => {
                    match name {
                        "queue_new" => {
                            queue = ControllerEventQueue::with_capacity(line.arg(0));
                            states = [false; 32];
                            times = [i64::MIN; 32];
                        }
                        "reset" => {
                            queue.reset(line.flag(0), &line.flags(1).try_into().unwrap());
                            states = line.flags(2).try_into().unwrap();
                        }
                        _ => panic!("unknown line {name}"),
                    }
                    return None;
                }
            })
        },
    );
}
