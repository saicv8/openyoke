//! Pure tree logic for branching conversations.
//!
//! A conversation is a tree of nodes; each node is one interaction (a user
//! question + the AI answer). `parentId` is null for a child of the implicit
//! virtual root (a new thread). The CONTEXT-ISOLATION INVARIANT lives here:
//! `ancestor_path` only ever walks `parentId` upward, so a node's generation
//! context is the root->parent chain and siblings are structurally unreachable.
//!
//! Everything works on the typed [`Node`] and is pure, so it is exhaustively
//! unit-tested without a running app or Ollama.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::model::Node;
use crate::providers::Message;

/// Next node id = max(existing ids) + 1. NOT len()+1 — deletions shrink the
/// list, and a length-based id would recycle a live id after a subtree delete,
/// silently re-parenting orphans or forging a phantom ancestor (a context leak).
pub fn next_node_id(nodes: &[Node]) -> u64 {
    nodes.iter().map(|n| n.id).max().unwrap_or(0) + 1
}

pub fn find_node(nodes: &[Node], id: u64) -> Option<&Node> {
    nodes.iter().find(|n| n.id == id)
}

/// Ordered root->parent ancestor nodes for `parent_id`.
///
/// Defended against corrupted/hand-edited files: a HashMap index (a miss ends
/// the walk), a visited-set (a repeat ends the walk on a cycle), and a hard
/// iteration cap. Returns the partial isolated chain rather than hanging.
/// `parent_id == None` (virtual root) yields an empty path.
pub fn ancestor_path(nodes: &[Node], parent_id: Option<u64>) -> Vec<&Node> {
    let index: HashMap<u64, &Node> = nodes.iter().map(|n| (n.id, n)).collect();

    let mut chain: Vec<&Node> = Vec::new();
    let mut seen: HashSet<u64> = HashSet::new();
    let cap = nodes.len() + 1;
    let mut current = parent_id;
    let mut steps = 0;

    while let Some(id) = current {
        if steps >= cap {
            break; // defensive cap
        }
        steps += 1;
        if !seen.insert(id) {
            break; // cycle
        }
        let node = match index.get(&id) {
            Some(node) => *node,
            None => break, // dangling parent; keep what we have
        };
        chain.push(node);
        current = node.parent_id;
    }

    chain.reverse(); // parent->root becomes root->parent  (LOAD-BEARING)
    chain
}

/// Flatten the ancestor path into chat messages, then append the new question
/// as the final user turn. Every ancestor emits BOTH a user turn (question)
/// and an assistant turn (answer), even when empty, so the strict
/// user/assistant alternation the providers expect is never broken.
pub fn build_chat_messages(path: &[&Node], new_question: &str) -> Vec<Message> {
    let mut messages = Vec::with_capacity(path.len() * 2 + 1);
    for node in path {
        messages.push(Message::user(&node.question));
        messages.push(Message::assistant(&node.answer));
    }
    messages.push(Message::user(new_question));
    messages
}

/// Remove `root_id` and its entire subtree. Returns (surviving nodes, removed
/// ids). Surviving ids/edges are preserved (no renumber). Iterative closure so
/// depth can't overflow the stack.
pub fn delete_subtree(nodes: &[Node], root_id: u64) -> (Vec<Node>, Vec<u64>) {
    if find_node(nodes, root_id).is_none() {
        return (nodes.to_vec(), Vec::new());
    }

    let mut removed: HashSet<u64> = HashSet::new();
    removed.insert(root_id);
    loop {
        let mut grew = false;
        for node in nodes {
            if removed.contains(&node.id) {
                continue;
            }
            if let Some(parent) = node.parent_id {
                if removed.contains(&parent) {
                    removed.insert(node.id);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }

    let survivors: Vec<Node> = nodes.iter().filter(|n| !removed.contains(&n.id)).cloned().collect();
    let mut removed_ids: Vec<u64> = removed.into_iter().collect();
    removed_ids.sort_unstable();
    (survivors, removed_ids)
}

/// Set a node's canvas position. Returns the updated node clone, or None.
pub fn set_position(nodes: &mut [Node], id: u64, x: f64, y: f64) -> Option<Node> {
    let node = nodes.iter_mut().find(|n| n.id == id)?;
    node.x = x;
    node.y = y;
    Some(node.clone())
}

/// A change to one node's place in the graph: where it is, and whether its
/// follow-ups are folded away. A field left out stays as it is.
#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodeLayout {
    pub id: u64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub collapsed: Option<bool>,
}

/// Apply layout changes to many nodes at once, as Tidy does. Nothing changes
/// unless every node named is there; otherwise the first missing id is the
/// error.
pub fn apply_layout(nodes: &mut [Node], changes: &[NodeLayout]) -> Result<(), u64> {
    let index: HashMap<u64, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    if let Some(missing) = changes.iter().find(|c| !index.contains_key(&c.id)) {
        return Err(missing.id);
    }
    for change in changes {
        let node = &mut nodes[index[&change.id]];
        if let Some(x) = change.x {
            node.x = x;
        }
        if let Some(y) = change.y {
            node.y = y;
        }
        if let Some(collapsed) = change.collapsed {
            node.collapsed = collapsed;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, parent: Option<u64>, q: &str, a: &str) -> Node {
        Node {
            id,
            parent_id: parent,
            question: q.to_string(),
            answer: a.to_string(),
            model: "m".to_string(),
            ..Default::default()
        }
    }

    fn ids<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Vec<u64> {
        nodes.into_iter().map(|n| n.id).collect()
    }

    #[test]
    fn next_node_id_empty_is_one() {
        assert_eq!(next_node_id(&[]), 1);
    }

    #[test]
    fn next_node_id_is_max_plus_one_not_len() {
        let nodes = vec![node(1, None, "", ""), node(2, Some(1), "", ""), node(5, Some(2), "", "")];
        assert_eq!(next_node_id(&nodes), 6); // len+1 would wrongly be 4
    }

    #[test]
    fn next_node_id_after_delete_is_collision_safe() {
        // 2 and 3 are siblings under 1; deleting leaf 2 leaves [1, 3].
        let nodes = vec![node(1, None, "", ""), node(2, Some(1), "", ""), node(3, Some(1), "", "")];
        let (survivors, removed) = delete_subtree(&nodes, 2); // leaves [1, 3]
        assert_eq!(removed, vec![2]);
        // max(1,3)+1 = 4: never collides with a surviving id, and not len+1 (== 3).
        assert_eq!(next_node_id(&survivors), 4);
    }

    #[test]
    fn find_node_hit_and_miss() {
        let nodes = vec![node(1, None, "", "")];
        assert!(find_node(&nodes, 1).is_some());
        assert!(find_node(&nodes, 9).is_none());
    }

    #[test]
    fn ancestor_path_virtual_root_is_empty() {
        let nodes = vec![node(1, None, "q", "a")];
        assert!(ancestor_path(&nodes, None).is_empty());
    }

    #[test]
    fn ancestor_path_root_to_parent_order() {
        // 1 <- 2 <- 3
        let nodes = vec![
            node(1, None, "q1", "a1"),
            node(2, Some(1), "q2", "a2"),
            node(3, Some(2), "q3", "a3"),
        ];
        let path = ancestor_path(&nodes, Some(3));
        let ids: Vec<u64> = ids(path.iter().copied());
        assert_eq!(ids, vec![1, 2, 3]); // would be [3,2,1] without reverse()
    }

    #[test]
    fn ancestor_path_excludes_siblings() {
        // parent 1 with children 2 and 3
        let nodes = vec![
            node(1, None, "q1", "a1"),
            node(2, Some(1), "q2", "a2"),
            node(3, Some(1), "q3", "a3"),
        ];
        // Creating a child under node 2: context is [1, 2]; node 3's branch is invisible.
        let path = ancestor_path(&nodes, Some(2));
        let ids: Vec<u64> = ids(path.iter().copied());
        assert_eq!(ids, vec![1, 2]);
        assert!(!ids.contains(&3)); // sibling branch excluded
    }

    /// Retrying an answer adds a sibling with the same question. The model
    /// must see exactly what it saw the first time: the same ancestors, and
    /// nothing from the original answer or what was asked under it.
    #[test]
    fn a_retried_sibling_has_exactly_the_original_context() {
        let nodes = vec![
            node(1, None, "q1", "a1"),
            node(2, Some(1), "why?", "first answer"),
            node(3, Some(2), "follow-up", "a3"),
            node(4, Some(1), "why?", "second answer"), // the retry
        ];
        let original = find_node(&nodes, 2).unwrap();
        let retry = find_node(&nodes, 4).unwrap();
        let first_time = ancestor_path(&nodes, original.parent_id);
        let again = ancestor_path(&nodes, retry.parent_id);
        assert_eq!(ids(first_time.iter().copied()), ids(again.iter().copied()));
        assert_eq!(
            build_chat_messages(&first_time, &original.question),
            build_chat_messages(&again, &retry.question)
        );
        let seen = ids(again.iter().copied());
        assert!(!seen.contains(&2) && !seen.contains(&3));
    }

    #[test]
    fn ancestor_path_excludes_cousins() {
        // Two branches under root: A(2)->A2(4), B(3)->B2(5). A2's context never sees B.
        let nodes = vec![
            node(1, None, "root_q", "root_a"),
            node(2, Some(1), "a_q", "a_a"),
            node(3, Some(1), "b_q", "b_a"),
            node(4, Some(2), "a2_q", "a2_a"),
            node(5, Some(3), "b2_q", "b2_a"),
        ];
        let path = ancestor_path(&nodes, Some(4));
        let ids: Vec<u64> = ids(path.iter().copied());
        assert_eq!(ids, vec![1, 2, 4]);
        assert!(!ids.contains(&3) && !ids.contains(&5)); // B-branch invisible
    }

    #[test]
    fn ancestor_path_terminates_on_cycle() {
        // 1 -> 2 -> 1 (cycle)
        let nodes = vec![node(1, Some(2), "q1", "a1"), node(2, Some(1), "q2", "a2")];
        let path = ancestor_path(&nodes, Some(1));
        assert!(path.len() <= 2); // terminates, no hang
    }

    #[test]
    fn ancestor_path_self_loop_terminates() {
        let nodes = vec![node(1, Some(1), "q1", "a1")];
        let path = ancestor_path(&nodes, Some(1));
        assert!(path.len() <= 1);
    }

    #[test]
    fn ancestor_path_dangling_parent_stops() {
        let nodes = vec![node(2, Some(999), "q2", "a2")];
        let path = ancestor_path(&nodes, Some(2));
        let ids: Vec<u64> = ids(path.iter().copied());
        assert_eq!(ids, vec![2]); // 999 is dangling; walk stops cleanly
    }

    #[test]
    fn build_chat_messages_empty_path_single_turn() {
        let messages = build_chat_messages(&[], "hi");
        assert_eq!(messages, vec![Message::user("hi")]);
    }

    #[test]
    fn build_chat_messages_alternates_roles() {
        let nodes = [node(1, None, "q1", "a1"), node(2, Some(1), "q2", "a2")];
        let path: Vec<&Node> = nodes.iter().collect();
        let messages = build_chat_messages(&path, "q3");
        assert_eq!(
            messages,
            vec![
                Message::user("q1"),
                Message::assistant("a1"),
                Message::user("q2"),
                Message::assistant("a2"),
                Message::user("q3"),
            ]
        );
    }

    #[test]
    fn build_chat_messages_preserves_empty_turns() {
        let nodes = [node(1, None, "", "")];
        let path: Vec<&Node> = nodes.iter().collect();
        let messages = build_chat_messages(&path, "next");
        assert_eq!(messages.len(), 3); // empty question + empty answer + new question
        assert_eq!(messages[0], Message::user(""));
        assert_eq!(messages[1], Message::assistant(""));
    }

    #[test]
    fn delete_subtree_leaf_only() {
        let nodes = vec![node(1, None, "", ""), node(2, Some(1), "", "")];
        let (survivors, removed) = delete_subtree(&nodes, 2);
        assert_eq!(removed, vec![2]);
        assert_eq!(survivors.len(), 1);
    }

    #[test]
    fn delete_subtree_cascades_descendants() {
        // 1 <- 2 <- 3, and sibling 4 under 1
        let nodes = vec![
            node(1, None, "", ""),
            node(2, Some(1), "", ""),
            node(3, Some(2), "", ""),
            node(4, Some(1), "", ""),
        ];
        let (survivors, removed) = delete_subtree(&nodes, 2);
        assert_eq!(removed, vec![2, 3]);
        let ids: Vec<u64> = ids(&survivors);
        assert_eq!(ids, vec![1, 4]);
    }

    #[test]
    fn delete_subtree_unknown_id_is_noop() {
        let nodes = vec![node(1, None, "", "")];
        let (survivors, removed) = delete_subtree(&nodes, 42);
        assert!(removed.is_empty());
        assert_eq!(survivors.len(), 1);
    }

    #[test]
    fn set_position_updates_xy() {
        let mut nodes = vec![node(1, None, "", "")];
        let updated = set_position(&mut nodes, 1, 12.5, 34.0).unwrap();
        assert_eq!(updated.x, 12.5);
        assert_eq!(updated.y, 34.0);
        assert_eq!(nodes[0].x, 12.5);
        assert!(set_position(&mut nodes, 99, 1.0, 1.0).is_none());
    }

    #[test]
    fn apply_layout_moves_and_folds_only_what_it_names() {
        let mut nodes = vec![node(1, None, "q1", "a1"), node(2, Some(1), "q2", "a2")];
        nodes[1].x = 5.0;
        apply_layout(
            &mut nodes,
            &[
                NodeLayout {
                    id: 1,
                    x: Some(10.0),
                    y: Some(20.0),
                    collapsed: Some(true),
                },
                NodeLayout {
                    id: 2,
                    y: Some(200.0),
                    ..Default::default()
                },
            ],
        )
        .unwrap();
        assert_eq!(
            (nodes[0].x, nodes[0].y, nodes[0].collapsed),
            (10.0, 20.0, true)
        );
        assert_eq!(
            (nodes[1].x, nodes[1].y, nodes[1].collapsed),
            (5.0, 200.0, false)
        );
    }

    #[test]
    fn apply_layout_changes_nothing_if_a_node_is_missing() {
        let mut nodes = vec![node(1, None, "q1", "a1")];
        let before = nodes.clone();
        let changes = [
            NodeLayout {
                id: 1,
                x: Some(99.0),
                ..Default::default()
            },
            NodeLayout {
                id: 7,
                collapsed: Some(true),
                ..Default::default()
            },
        ];
        assert_eq!(apply_layout(&mut nodes, &changes), Err(7));
        assert_eq!(nodes, before);
    }
}
