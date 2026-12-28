// Marking what a search matched. DOM-free, so node --test can check it.

/// Split `text` into `{ text, match }` pieces, where the matching ones are the
/// words of `query`, whatever their case. The pieces join back into `text`.
export function markWords(text, query) {
  // Longest first, so "moons" isn't marked as "moon" and a loose "s".
  const words = query
    .split(/\s+/)
    .filter(Boolean)
    .sort((a, b) => b.length - a.length)
    .map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  if (!words.length) return text ? [{ text, match: false }] : [];
  // With one capturing group, split() puts the matches at the odd places.
  return text
    .split(new RegExp(`(${words.join('|')})`, 'giu'))
    .map((piece, i) => ({ text: piece, match: i % 2 === 1 }))
    .filter((piece) => piece.text);
}
