// The model list as `list_all_models` sends it: groups, one per provider,
// each with its models. Finding, filtering and choosing among them, and
// saying where a prompt to each one goes. DOM-free, so node --test can
// check it.

/// A model's reference, as nodes and settings store it: `provider:id`.
export function refOf(model) {
  return `${model.provider}:${model.id}`;
}

/// Where a prompt to `model` goes: "Local" if it runs on this computer,
/// otherwise "Cloud · " and the provider's name.
export function whereLabel(group, model) {
  return model.local ? 'Local' : `Cloud · ${group.label}`;
}

/// Every model, with the group it's in, in list order.
export function allModels(groups) {
  return groups.flatMap((group) => (group.models || []).map((model) => ({ ref: refOf(model), model, group })));
}

/// The listed model with reference `ref`, or null.
export function findModel(groups, ref) {
  if (!ref) return null;
  return allModels(groups).find((entry) => entry.ref === ref) || null;
}

/// The groups again, keeping only the models whose name or provider
/// contains every word of `query` (any case). Groups left empty go.
export function filterGroups(groups, query) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return groups
    .map((group) => ({
      ...group,
      models: (group.models || []).filter((model) => {
        const haystack = `${model.id} ${group.label} ${model.local ? 'local' : 'cloud'}`.toLowerCase();
        return words.every((word) => haystack.includes(word));
      }),
    }))
    .filter((group) => group.models.length);
}

/// Which model to use. `wanted` is the conversation's own model and
/// `fallback` the last one chosen, which a conversation with no model of its
/// own starts with.
///
/// When the model asked for isn't listed (Ollama isn't running, a key was
/// removed), another stands in, and that one is local if any local model is
/// listed: a question should never move to the cloud without someone
/// choosing that. `missing` names what was asked for and isn't there, so the
/// switch can be said; `ref` is empty when there are no models at all.
export function resolveModel(groups, wanted, fallback) {
  if (findModel(groups, wanted)) return { ref: wanted, missing: null };
  const last = findModel(groups, fallback);
  if (!wanted && last) return { ref: fallback, missing: null };

  const missing = wanted || fallback || null;
  const models = allModels(groups);
  const firstLocal = models.find((entry) => entry.model.local);
  if (last && (last.model.local || !firstLocal)) return { ref: fallback, missing };
  if (firstLocal) return { ref: firstLocal.ref, missing };
  return { ref: models.length ? models[0].ref : '', missing };
}
