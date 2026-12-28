// What a screen reader hears for a card on the graph. DOM-free, so node
// --test can check it.
import { truncate } from './util.js';

const ENDED = { stopped: 'Stopped', interrupted: 'Interrupted', truncated: 'Incomplete' };

function plural(count, word) {
  return `${count} ${word}${count === 1 ? '' : 's'}`;
}

/// "Turn 2. How big is it? Answer: 5268 km across. 3 follow-ups, folded away."
/// `turn` is the node's place on its path and `below` how many nodes are
/// under it.
export function nodeLabel(node, { turn, below }) {
  const parts = [`Turn ${turn}`, truncate(node.question, 160) || 'Empty question'];
  const kind = node.status?.kind;
  const answer = truncate(node.answer, 160);
  if (kind === 'streaming') parts.push('Being answered');
  else if (kind === 'failed') parts.push(`Failed: ${node.status.error}`);
  else {
    if (ENDED[kind]) parts.push(ENDED[kind]);
    if (answer) parts.push(`Answer: ${answer}`);
  }
  if (below) parts.push(plural(below, 'follow-up') + (node.collapsed ? ', folded away' : ''));
  // Each part is a sentence, so the voice pauses between them.
  return parts.map((part) => (/[.?!…]$/.test(part) ? part : `${part}.`)).join(' ');
}
