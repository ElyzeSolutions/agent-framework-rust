//! Readers of long answers and of random answers.

use agent_framework_blocks::{Answer, Cutter, End, Phase, Reason, Since};

use crate::random::Random;
use crate::reader::Reader;
use crate::support::rules;

#[test]
fn an_answer_of_200_000_characters_has_no_long_event() {
    let word = "\"é\" \u{1F600}\u{1}\n";
    let texts = [
        "x".repeat(200_000),
        word.repeat(200_000 / word.chars().count()),
        format!("```card\n{}\n```\n", word.repeat(30_000)),
        "- one long item of a list\n".repeat(7_000),
        "```a\n```\n\n".repeat(4_000),
    ];
    for text in texts {
        let mut answer = Answer::new();
        let mut cutter = Cutter::new(rules());
        let mut live = Reader::default();
        for char in text.chars() {
            let ops = cutter.push(char.encode_utf8(&mut [0; 4]));
            if !ops.is_empty() {
                answer.apply(ops);
                let Since::Changes(changes) = answer.changes_since(live.last) else {
                    panic!("a change")
                };
                live.change(&changes);
                live.events.clear();
            }
        }
        answer.apply(cutter.finish(End::Complete));
        live.read(&answer);
        live.check(&answer);
        let mut late = Reader::default();
        assert!(late.read(&answer) > 1, "more than one event");
        late.check(&answer);
        assert!(answer.state().len() > 1, "more than one piece");
        let mut other = Answer::new();
        other.follow(answer.clone());
        let mut far = Reader::default();
        far.read(&other);
        far.check(&answer);
    }
}

#[test]
fn readers_agree_for_random_answers() {
    for seed in 0..5_000 {
        let mut random = Random::new(seed);
        let mut answer = Answer::new();
        let mut readers = vec![Reader::default(); 3];
        let mut other = Answer::new();
        let mut far = Reader::default();
        for _ in 0..random.below(5) {
            if random.below(2) == 0 {
                answer.start_part(Phase::Answer);
            }
            let text = random.wild();
            let mut cutter = Cutter::starting_at(rules(), answer.next_block());
            for part in random.cut(&text) {
                answer.apply(cutter.push(part));
                answer.apply(cutter.flush());
                match random.below(40) {
                    0 => answer.withdraw(answer.next_block().saturating_sub(2), Reason::Refused),
                    1 => answer.set_phase(0, Phase::Comment),
                    2 => answer.set_phase(0, Phase::Answer),
                    3 => {
                        let stored = serde_json::to_string(&answer).expect("JSON");
                        other.follow(serde_json::from_str(&stored).expect("an answer"));
                        far.read(&other);
                    }
                    number => {
                        if let Some(reader) = readers.get_mut(number - 4) {
                            reader.read(&answer);
                            reader.check(&answer);
                        }
                    }
                }
            }
            answer.apply(cutter.finish(End::Complete));
            let last = random.wild();
            if random.below(4) == 0
                && let Some(rewrite) = answer.compare(&last, rules())
            {
                answer.settle(rewrite);
                assert_eq!(answer.compare(&last, rules()), None);
            }
        }
        for reader in &mut readers {
            reader.read(&answer);
            reader.check(&answer);
        }
        other.follow(answer.clone());
        far.read(&other);
        far.check(&answer);
    }
}

/// A reader can go from one process to another one. The second one did not see each version that the reader has.
#[test]
fn readers_that_change_their_process_agree_for_random_answers() {
    for seed in 0..2_000 {
        let mut random = Random::new(seed);
        let mut processes = [Answer::new(), Answer::new(), Answer::new()];
        let mut readers = vec![Reader::default(); 3];
        let text = random.wild().repeat(1 + random.below(3));
        let mut cutter = Cutter::new(rules());
        for part in random.cut(&text) {
            let [writer, first, second] = &mut processes;
            writer.apply(cutter.push(part));
            writer.apply(cutter.flush());
            if random.below(10) == 0 {
                writer.withdraw(writer.next_block().saturating_sub(1), Reason::Refused);
            }
            for replica in [first, second] {
                if random.below(3) == 0 {
                    replica.follow(writer.clone());
                }
            }
            for reader in &mut readers {
                let process = &processes[random.below(3)];
                // A process that is behind has nothing for this reader.
                if process.last() >= reader.last {
                    reader.read(process);
                    reader.check(process);
                }
            }
        }
    }
}
