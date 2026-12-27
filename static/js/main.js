// Entry point. Importing a module wires up its part of the page; then boot.
import './composer.js';
import './conversations.js';
import './dialogs.js';
import './graph.js';
import './links.js';
import './models.js';
import './nodes.js';
import './pages.js';
import './pane.js';
import './search.js';
import './settings.js';
import './shortcuts.js';
import { boot } from './storage.js';
import './transcript.js';

boot();
