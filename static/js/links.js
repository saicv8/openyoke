// Links open outside the app: web links in the system browser, mail links in
// the mail app (open_link in Rust checks the scheme again). The window itself
// never follows a link, so no web page can load where the backend is
// reachable.
import { invoke } from './api.js';
import { statusDiv } from './dom.js';
import { SAFE_LINK_SCHEME } from './markdown.js';

function follow(event) {
  const link = event.target.closest?.('a[href]');
  if (!link) return;
  event.preventDefault();
  // A middle click opens a link too; other buttons only stop the window.
  if (event.type === 'auxclick' && event.button !== 1) return;
  const url = link.href;
  if (!SAFE_LINK_SCHEME.test(url)) return;
  invoke('open_link', { url }).catch((error) => {
    statusDiv.textContent = `Could not open the link: ${error}`;
  });
}

document.addEventListener('click', follow);
document.addEventListener('auxclick', follow);
