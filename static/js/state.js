// State shared between modules. A module can't reassign a `let` it imports, so
// everything more than one module writes lives on this object. State that only
// one module touches stays private to that module.
export const state = {
  // --- Conversations ---
  currentConversationId: null,
  // Every conversation's metadata, for the sidebar. Nodes are not kept here:
  // only the open conversation's are loaded, into nodeIndex below.
  conversations: [],

  // Said once after boot, e.g. that an old storage folder was upgraded.
  storageNotice: '',

  // --- Settings and models ---
  // The last model chosen in the picker, which new conversations start with.
  savedDefaultModel: '',
  // The model the composer will ask with, as `provider:id`. Empty when no
  // model is available.
  model: '',
  // Every provider's models, as `list_all_models` sent them.
  modelGroups: [],
  // Set when the saved model is missing at load; surfaced after boot finishes.
  modelWarning: '',
  // The composer's Web toggle, as the open conversation saved it. Off by
  // default: nothing goes to a search engine unless asked (VISION principle 1).
  webSearchOn: false,

  // --- The open conversation's graph ---
  nodeIndex: new Map(), // id -> node object (active conversation only)
  // The node the chat shows the path to: the context the next question gets.
  // Null is the virtual root, where a question starts a new thread. Saved on
  // the conversation, so it reopens where it was left.
  activeLeaf: null,
  // The node whose question is open for editing in the transcript, if any.
  editingNodeId: null,
  generating: false,
  // Where the next unconnected root should land, set when a new thread is started
  // by double-clicking empty canvas so the root appears where the user clicked.
  // Null means "lay it out automatically" (the + New thread button's behaviour).
  newRootPos: null,
};
