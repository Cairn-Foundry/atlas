// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The messages already sent, brought back in the field by the arrows as a shell does.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browse {
    /// Counted from the oldest message, so one arriving while browsing does not shift it.
    index: usize,
    /// What was in the field when browsing started.
    draft: String,
    /// What browsing put in the field; any other text there means it is over.
    pub recalled: String,
}

/// The browse that shows the message older than the one shown; none when there is none.
pub fn recall_previous(history: &[String], browse: Option<&Browse>, current_text: &str) -> Option<Browse> {
    let index = browse.map_or(history.len(), |browse| browse.index).checked_sub(1)?;
    Some(Browse {
        index,
        draft: browse.map_or_else(|| current_text.to_owned(), |browse| browse.draft.clone()),
        recalled: history.get(index)?.clone(),
    })
}

/// The text newer than the one shown, then the draft, which ends browsing; none when not browsing.
pub fn recall_next(history: &[String], browse: Option<&Browse>) -> Option<(Option<Browse>, String)> {
    let browse = browse.filter(|browse| browse.index < history.len())?;
    let index = browse.index + 1;
    Some(match history.get(index) {
        None => (None, browse.draft.clone()),
        Some(text) => {
            let next = Browse {
                index,
                recalled: text.clone(),
                ..browse.clone()
            };
            (Some(next), text.clone())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn goes_back_to_the_oldest_then_forward_to_the_draft() {
        let sent = history(&["first", "second"]);
        let second = recall_previous(&sent, None, "draft").expect("the second message");
        let first = recall_previous(&sent, Some(&second), "second").expect("the first message");
        assert_eq!((second.recalled.as_str(), first.recalled.as_str()), ("second", "first"));
        assert_eq!(recall_previous(&sent, Some(&first), "first"), None);

        let (again, text) = recall_next(&sent, Some(&first)).expect("the second message");
        assert_eq!(text, "second");
        assert_eq!(recall_next(&sent, again.as_ref()), Some((None, "draft".to_owned())));
        assert_eq!(recall_next(&sent, None), None);
    }

    #[test]
    fn a_history_emptied_while_browsing_recalls_nothing() {
        let browse = recall_previous(&history(&["only"]), None, "").expect("the message");
        assert_eq!(recall_previous(&[], Some(&browse), "only"), None);
        assert_eq!(recall_next(&[], Some(&browse)), None);
    }
}
