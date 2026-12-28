// What a new chat offers: a greeting for the time of day, and the start of a
// question to finish. DOM-free, so node --test can check it.

export const STARTERS = [
  { label: 'Explain something', text: "Explain this like I'm new to it: " },
  { label: 'Compare options', text: 'Compare these options and recommend one: ' },
  { label: 'Draft a message', text: 'Draft a short, friendly message that ' },
  { label: 'Find a bug', text: 'Help me find the bug in this code:\n\n' },
];

export function greeting(hour) {
  if (hour >= 5 && hour < 12) return 'Good morning';
  if (hour >= 12 && hour < 18) return 'Good afternoon';
  return 'Good evening';
}

/// `typed` with `starter` in front of it, in place of any other starter. What
/// was typed is never lost.
export function withStarter(typed, starter) {
  const other = STARTERS.map((s) => s.text).find((text) => typed.startsWith(text.trimEnd()));
  const rest = other ? typed.slice(other.trimEnd().length).trimStart() : typed;
  return starter + rest;
}
