//! The words for a microphone that gives no sound or too much
//! (`castcorder_core::micsound` decides which).

/// The banner's two parts for the silent microphones `labels`.
pub fn silent_text(labels: &[String], recording: bool) -> Option<(String, &'static str)> {
    if labels.is_empty() {
        return None;
    }
    let head = format!("No sound from {}.", labels.join(" or "));
    Some((
        head,
        if recording {
            " Your track is recording silence. Check that the microphone is on and not muted, or pick another one."
        } else {
            " Check that the microphone is on and not muted, or pick another one."
        },
    ))
}

/// The banner's two parts for the microphones `labels` that are too loud.
pub fn loud_text(labels: &[String]) -> Option<(String, &'static str)> {
    if labels.is_empty() {
        return None;
    }
    let are = if labels.len() == 1 { "is" } else { "are" };
    Some((
        format!("{} {are} too loud.", capital(&labels.join(" and "))),
        " Loud moments are distorted, and editing cannot repair them. Turn down the microphone's input level, or move back from it a little.",
    ))
}

/// The banner's two parts for a microphone that records the other people in
/// the call from the speakers.
pub fn spill_text(recording: bool) -> (&'static str, &'static str) {
    (
        "Your microphone picks up the others from your speakers.",
        if recording {
            " Their voices are in your recording now, and editing cannot take them out. Put on headphones, or turn your speakers down."
        } else {
            " In a take their voices would be in your recording, and editing cannot take them out. Put on headphones, or turn your speakers down."
        },
    )
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_silent_words_name_the_microphone() {
        assert_eq!(silent_text(&[], true), None);
        let (head, more) = silent_text(&["Blue Yeti".into()], true).unwrap();
        assert_eq!(head, "No sound from Blue Yeti.");
        assert!(more.contains("recording silence"));
        let two = ["Blue Yeti".to_string(), "Built-in".to_string()];
        assert_eq!(
            silent_text(&two, false).unwrap().0,
            "No sound from Blue Yeti or Built-in."
        );
    }

    #[test]
    fn the_spill_words_say_what_to_do() {
        assert!(spill_text(true).1.contains("in your recording now"));
        assert!(spill_text(false).1.contains("In a take"));
        assert!(spill_text(false).1.contains("Put on headphones"));
    }

    #[test]
    fn the_loud_words_name_the_microphone() {
        assert_eq!(loud_text(&[]), None);
        let head = |l: &[&str]| {
            let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            loud_text(&l).unwrap().0
        };
        assert_eq!(head(&["your microphone"]), "Your microphone is too loud.");
        assert_eq!(head(&["Yeti", "Webcam"]), "Yeti and Webcam are too loud.");
    }
}
