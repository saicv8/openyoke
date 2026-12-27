// Reads an answer out as it's written, for screen readers. The transcript is
// rebuilt as you move around and repainted on every frame, so it can't be a
// live region itself: it would be read again and again. This one, out of
// sight, gets each paragraph once, when it's finished.
import { finishedBlocks } from './answer.js';

const region = document.getElementById('answer-live');

let spoken = 0; // how many of the answer's blocks have been read out

function say(words) {
  if (!words) return;
  const line = document.createElement('p');
  line.textContent = words;
  region.appendChild(line);
}

/// A block as it should be heard: code is counted rather than read out, since
/// it can be long and is there to be gone through line by line.
function spokenWords(nodes) {
  const code = nodes.find((node) => node.matches?.('.code-block'))?.querySelector('pre');
  if (code) {
    const lines = code.textContent.trimEnd().split('\n').length;
    return `Code block, ${lines} line${lines === 1 ? '' : 's'}.`;
  }
  return nodes.map((node) => node.textContent).join(' ').trim();
}

export function announceStart() {
  region.replaceChildren();
  spoken = 0;
}

/// Say what's new in `element`, the answer on screen: every block but the one
/// still being written, or that one too once it's `done`.
export function announceAnswer(element, done = false) {
  const blocks = finishedBlocks(element);
  const upTo = done ? blocks.length : blocks.length - 1;
  for (; spoken < upTo; spoken += 1) say(spokenWords(blocks[spoken]));
}

/// Say how it ended.
export function announceEnd(status) {
  const how = { complete: 'Answer finished.', stopped: 'Answer stopped.', failed: `The question failed. ${status?.error}` };
  say(how[status?.kind] || 'The answer is incomplete.');
}
