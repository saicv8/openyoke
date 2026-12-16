// What a model can do, as short labels. `list_all_models` sends each model's
// capabilities; anything a provider couldn't tell comes as false or null and
// is left out rather than shown as "no". No DOM here, so it can be unit-tested.

/**
 * A token count, compactly: 131072 → "128K", 200000 → "200K", 1048576 → "1M".
 * A round decimal count is read in decimal units; otherwise a whole number
 * of 1024s is read in binary ones, which is how model makers quote those (a
 * 131,072-token window is "128K"). Decimal comes first because some round
 * decimal counts are whole 1024s too: 128,000 is 125 × 1024.
 */
export function formatTokens(tokens) {
  const unit = tokens % 1000 !== 0 && tokens % 1024 === 0 ? 1024 : 1000;
  if (tokens >= unit * unit) return `${Math.round((tokens / (unit * unit)) * 10) / 10}M`;
  if (tokens >= unit) return `${Math.round(tokens / unit)}K`;
  return String(tokens);
}

/**
 * Labels for what a model can do, e.g. ["Vision", "Tools", "128K context"].
 */
export function capabilityLabels(capabilities) {
  if (!capabilities) return [];
  const labels = [];
  if (capabilities.vision) labels.push('Vision');
  if (capabilities.pdf) labels.push('PDF');
  if (capabilities.tools) labels.push('Tools');
  if (capabilities.thinking) labels.push('Thinking');
  if (capabilities.contextWindow) labels.push(`${formatTokens(capabilities.contextWindow)} context`);
  return labels;
}
