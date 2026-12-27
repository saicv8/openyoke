//! Search across every conversation, for the ⌘K palette.
//!
//! It reads the conversation files each time rather than keeping an index:
//! there's nothing to go stale, and a personal history is small enough to
//! scan. Matching ignores case. Every word of the query has to be there, in
//! any order, within one node (its question and answer together) or one title.

use serde::Serialize;

use crate::model::{Conversation, Node};

/// The most hits returned. Past this, another word is more use than more rows.
pub const MAX_HITS: usize = 50;
/// How much of the text a snippet shows either side of the match, in characters.
const BEFORE: usize = 40;
const AFTER: usize = 110;

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub conversation_id: u64,
    /// None when it's the conversation's title that matched.
    pub node_id: Option<u64>,
    pub title: String,
    /// The text around the match. Empty for a title.
    pub snippet: String,
}

/// Text ready to search: runs of whitespace are one space, and `folded` is
/// `chars` in lower case, one for one, so a place in either is the same place
/// in the other. (Lower-casing a whole string can change its length.)
struct Text {
    chars: Vec<char>,
    folded: Vec<char>,
}

impl Text {
    fn new(raw: &str) -> Text {
        let chars: Vec<char> = raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
        let folded = chars.iter().map(|&c| c.to_lowercase().next().unwrap_or(c)).collect();
        Text { chars, folded }
    }

    fn find(&self, needle: &Text) -> Option<usize> {
        if needle.folded.is_empty() {
            return None;
        }
        self.folded.windows(needle.folded.len()).position(|window| window == needle.folded)
    }

    /// The text around the match at `at`, cut between words where it can be,
    /// with "…" where something was left out.
    fn snippet(&self, at: usize, len: usize) -> String {
        let end_of_match = (at + len).min(self.chars.len());
        let mut start = at.saturating_sub(BEFORE);
        let mut end = (end_of_match + AFTER).min(self.chars.len());
        if start > 0 {
            // On to the next word, but never past the match.
            if let Some(space) = self.chars[start..at].iter().position(|&c| c == ' ') {
                start += space + 1;
            }
        }
        if end < self.chars.len() {
            if let Some(space) = self.chars[end_of_match..end].iter().rposition(|&c| c == ' ') {
                end = end_of_match + space;
            }
        }
        let shown: String = self.chars[start..end].iter().collect();
        let before = if start > 0 { "…" } else { "" };
        let after = if end < self.chars.len() { "…" } else { "" };
        format!("{before}{shown}{after}")
    }
}

/// What to look for: each word, and all of them together as typed.
pub struct Query {
    phrase: Text,
    words: Vec<Text>,
}

impl Query {
    /// None for a query with nothing in it.
    pub fn new(raw: &str) -> Option<Query> {
        let words: Vec<Text> = raw.split_whitespace().map(Text::new).collect();
        (!words.is_empty()).then(|| Query { phrase: Text::new(raw), words })
    }

    fn all_in(&self, texts: &[Text]) -> bool {
        self.words.iter().all(|word| texts.iter().any(|text| text.find(word).is_some()))
    }

    /// The snippet for a node, if it matches: around the words as typed if
    /// they're together somewhere, or else around the first one found.
    fn in_node(&self, node: &Node) -> Option<String> {
        let texts = [Text::new(&node.question), Text::new(&node.answer)];
        if !self.all_in(&texts) {
            return None;
        }
        std::iter::once(&self.phrase)
            .chain(&self.words)
            .find_map(|needle| {
                texts
                    .iter()
                    .find_map(|text| text.find(needle).map(|at| text.snippet(at, needle.chars.len())))
            })
    }
}

/// Everything in `conversations` that matches: titles first, then nodes, each
/// with the most recently used conversation first and its newest node first.
pub fn search(conversations: impl Iterator<Item = Conversation>, query: &Query) -> Vec<Hit> {
    let mut titles = Vec::new();
    let mut nodes = Vec::new();
    for Conversation { meta, nodes: asked, .. } in conversations {
        let hit = |node_id, snippet| Hit {
            conversation_id: meta.id,
            node_id,
            title: meta.title.clone(),
            snippet,
        };
        if query.all_in(&[Text::new(&meta.title)]) {
            titles.push((meta.updated_at, 0, hit(None, String::new())));
        }
        for node in &asked {
            if let Some(snippet) = query.in_node(node) {
                nodes.push((meta.updated_at, node.id, hit(Some(node.id), snippet)));
            }
        }
    }
    for hits in [&mut titles, &mut nodes] {
        hits.sort_by_key(|(used, node, hit)| std::cmp::Reverse((*used, hit.conversation_id, *node)));
    }
    titles.into_iter().chain(nodes).map(|(_, _, hit)| hit).take(MAX_HITS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ConversationMeta;

    fn conversation(id: u64, title: &str, updated_at: u64, nodes: &[(&str, &str)]) -> Conversation {
        let mut conversation = Conversation::new(ConversationMeta {
            id,
            title: title.into(),
            updated_at,
            ..Default::default()
        });
        conversation.nodes = (1..)
            .zip(nodes)
            .map(|(id, (question, answer))| Node {
                id,
                question: question.to_string(),
                answer: answer.to_string(),
                ..Default::default()
            })
            .collect();
        conversation
    }

    fn find(conversations: &[Conversation], query: &str) -> Vec<Hit> {
        search(conversations.iter().cloned(), &Query::new(query).unwrap())
    }

    fn places(hits: &[Hit]) -> Vec<(u64, Option<u64>)> {
        hits.iter().map(|hit| (hit.conversation_id, hit.node_id)).collect()
    }

    #[test]
    fn finds_words_in_questions_and_answers_whatever_their_case() {
        let all = [conversation(1, "Space", 1, &[("How many moons?", "Jupiter has 95."), ("And Mars?", "Two.")])];
        assert_eq!(places(&find(&all, "MOONS")), vec![(1, Some(1))]);
        assert_eq!(places(&find(&all, "jupiter")), vec![(1, Some(1))]);
        assert_eq!(places(&find(&all, "mar")), vec![(1, Some(2))], "part of a word is enough");
        assert!(find(&all, "saturn").is_empty());
    }

    #[test]
    fn every_word_must_be_in_the_same_node() {
        let all = [conversation(1, "Space", 1, &[("How many moons?", "Jupiter has 95."), ("And Mars?", "Two.")])];
        assert_eq!(places(&find(&all, "jupiter moons")), vec![(1, Some(1))], "in any order");
        assert!(find(&all, "jupiter mars").is_empty());
    }

    #[test]
    fn titles_come_first_then_the_most_recently_used() {
        let all = [
            conversation(1, "Bread", 10, &[("Why does bread rise?", "Yeast."), ("Which bread flour?", "Strong.")]),
            conversation(2, "Lunch", 20, &[("Bread or rice?", "Rice.")]),
        ];
        assert_eq!(places(&find(&all, "bread")), vec![(1, None), (2, Some(1)), (1, Some(2)), (1, Some(1))]);
        assert_eq!(find(&all, "bread")[0].snippet, "");
    }

    #[test]
    fn returns_no_more_than_the_limit() {
        let nodes = vec![("bread", ""); MAX_HITS + 10];
        assert_eq!(find(&[conversation(1, "Lunch", 1, &nodes)], "bread").len(), MAX_HITS);
    }

    #[test]
    fn a_blank_query_is_no_query() {
        assert!(Query::new(" \n ").is_none());
    }

    #[test]
    fn a_short_text_is_its_own_snippet() {
        let all = [conversation(1, "Space", 1, &[("How  many\nmoons?", "")])];
        assert_eq!(find(&all, "many moons")[0].snippet, "How many moons?", "across a line break too");
    }

    #[test]
    fn a_snippet_is_a_window_around_the_match_cut_between_words() {
        let text = format!("{}needle {}", "before ".repeat(40), "after ".repeat(60));
        let all = [conversation(1, "Hay", 1, &[("q", &text)])];
        let snippet = &find(&all, "needle")[0].snippet;
        assert!(snippet.starts_with("…before ") && snippet.ends_with(" after…"), "{snippet}");
        assert!(snippet.contains(" needle "));
        assert!(snippet.chars().count() <= BEFORE + "needle".len() + AFTER + 2);
    }

    #[test]
    fn a_snippet_prefers_the_words_together() {
        let all = [conversation(1, "X", 1, &[("moons", &format!("{}the moons of Jupiter", "filler ".repeat(40)))])];
        assert!(find(&all, "moons of")[0].snippet.ends_with("the moons of Jupiter"));
    }

    /// 'İ' is two characters in lower case, and "月" three bytes: neither may
    /// shift the window or split a character.
    #[test]
    fn other_scripts_keep_their_place() {
        let text = format!("{}needle{}", "İ".repeat(60), "月".repeat(200));
        let all = [conversation(1, "X", 1, &[("q", &text)])];
        let snippet = &find(&all, "NEEDLE")[0].snippet;
        assert_eq!(*snippet, format!("…{}needle{}…", "İ".repeat(BEFORE), "月".repeat(AFTER)));
        assert_eq!(places(&find(&all, "月月")), vec![(1, Some(1))]);
    }

    #[test]
    fn a_word_too_long_to_show_is_left_out_whole() {
        let all = [conversation(1, "X", 1, &[("q", &format!("{} end", "a".repeat(300)))])];
        assert_eq!(find(&all, "end")[0].snippet, "…end");
    }
}
