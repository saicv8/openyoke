// How the sidebar groups conversations: Starred, then the rest by when they
// were last updated. DOM-free, so node --test can check it.

/// Midnight, local time, `days` days before the day `now` falls on. Built from
/// calendar fields rather than by subtracting 24 hours, so the 23- and 25-hour
/// days around a clock change still start at midnight.
function dayStart(now, days) {
  const date = new Date(now);
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() - days).getTime();
}

/// Most recently updated first. Ids only grow, so they settle a tie.
export function byRecency(a, b) {
  return (b.updatedAt || 0) - (a.updatedAt || 0) || b.id - a.id;
}

/// `conversations` as the sidebar shows them: `[{ label, conversations }]`,
/// most recent first, without empty groups. A starred conversation is listed
/// under Starred only. One dated in the future (the clock was set back) counts
/// as today, and one with no date as older.
export function groupConversations(conversations, now = Date.now()) {
  const groups = [
    { label: 'Today', from: dayStart(now, 0) },
    { label: 'Yesterday', from: dayStart(now, 1) },
    { label: 'Previous 7 days', from: dayStart(now, 7) },
    { label: 'Previous 30 days', from: dayStart(now, 30) },
    { label: 'Older', from: -Infinity },
  ].map((group) => ({ ...group, conversations: [] }));
  const starred = { label: 'Starred', conversations: [] };

  [...conversations].sort(byRecency).forEach((conversation) => {
    const group = conversation.starred
      ? starred
      : groups.find(({ from }) => (conversation.updatedAt || 0) >= from);
    group.conversations.push(conversation);
  });

  return [starred, ...groups]
    .filter((group) => group.conversations.length)
    .map(({ label, conversations: members }) => ({ label, conversations: members }));
}
