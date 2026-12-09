// Small text helpers shared by the graph, the transcript and the sidebar.

export function truncate(text, max) {
  const clean = (text || '').replace(/\s+/g, ' ').trim();
  return clean.length > max ? `${clean.slice(0, max)}…` : clean;
}

// Known provider prefixes. A model is stored as `provider:id`; anything without
// one of these prefixes is a bare Ollama id from before providers were tagged.
export const PROVIDERS = { ollama: 'Ollama', anthropic: 'Anthropic', openai: 'OpenAI', google: 'Google' };

/// Split a stored `provider:id` into { provider, id } for display. The id itself
/// can contain colons (`ollama:llama3.2:1b`), so only the FIRST segment is ever
/// treated as the provider, and only when it's one we recognise.
export function splitModel(model) {
  const raw = (model || '').trim();
  if (!raw) return { provider: '', id: '' };
  const colon = raw.indexOf(':');
  const head = colon === -1 ? raw : raw.slice(0, colon);
  if (colon !== -1 && PROVIDERS[head]) {
    return { provider: head, id: raw.slice(colon + 1) };
  }
  return { provider: 'ollama', id: raw }; // bare id -> Ollama (backend default)
}
