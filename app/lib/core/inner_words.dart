/// Words with which the engine and its drivers talk about themselves.
final _inner = RegExp(
  r'\b(epoch|read-?back|hydrat\w*|capabilit\w*|descriptors?|preflight|payload'
  r'|request[_ ]id|schema|registry|roster|token|revision|generation|receipt'
  r'|provider|proposal|dispatch\w*|advertised|replayed|preview_id'
  r'|scope|uncertain|raw diagnostics|connection command)\b'
  r'|\bsession (changed|or|ended|closed|is|not|unavailable|required)\b'
  r'|\bsession/|\bor session\b'
  r'|\b(mixer|shared|native|group|capture|snapshot) session\b'
  r'|\b(native|engine) (library|operation|client|inventory|session|request'
  r'|control|node|console|command)\b'
  r'|\b(another|this desk) session\b'
  r'|\bengine (rejected|not|already)\b|\b(for|a|available|no) verified\b'
  r'|\b(native|invalid|unverified|authority|inventory|inflated?|CRC)\b'
  r'|\b(requires?|independently) verified\b|\bnot (been )?certified\b'
  r'|\b(guard(ed)?|topology|canonical|manifest|witness|permit|mask|detent'
  r'|leaf|codec|observations?|observer|participants?|coupling|encoding'
  r'|panicked|superseded|algorithm|catalogue|coordinates?|disconnected client'
  r'|client (disconnected|detached|changed|unavailable)|link polic(y|ies)'
  r'|(source|mixer|link|send|output|input) (identity|context|selector'
  r'|relationship))\b'
  r'|^(missing|duplicate|unexpected|incomplete|extra|unsupported)\b'
  r'[\w /-]*\b(request|review|operation|ids?|fields?|keys?|path|selector|order'
  r'|baseline|readings?|preview|count|contribution|step|action|selection'
  r'|pair|control|mapping|source|target|response|frame|level)\b',
  caseSensitive: false,
);

/// The engine tells its own screens what to press. Here it has other names.
const _exact = {
  'browser app is missing from this installation':
      'The browser app is missing. Install OpenFader again.',
  'flutter web assets are unavailable. build and bundle the web app first':
      'The browser app is missing. Install OpenFader again.',
  'pull again': 'Main changed',
  'compare again': 'The mixer changed',
  'the mixer changed since the comparison. compare again':
      'The mixer changed. Open the show again.',
  'check input paths and compare again': 'Check input paths',
};

/// The driver puts its own name before what it says.
final _driver = RegExp(
  r'^(?:[A-Z]{3,5}\d*|[a-z]{1,5}\d+[a-z]?|xair|engine)(?: native)?: (?=\S)',
);

/// [text] without the name of a part of the engine before it.
String withoutDriver(String text) {
  final cut = text.replaceFirst(_driver, '');
  return cut == text || cut.isEmpty
      ? text
      : cut[0].toUpperCase() + cut.substring(1);
}

/// How a sentence for a person starts. What starts another way and says no
/// more than one thing is a note of the engine.
const _sentence =
    r'^(?!(the|this|that|these|your|you|an?|another|others|nothing|nobody'
    r'|somebody|some|it|its|there|no|not|only|all|both|use|choose|select|check'
    r'|wait|open|reopen|close|connect|turn|try|stop|clear|unlock|unlink|mute'
    r'|review|refresh|lower|raise|could|cannot|keep|allow)\b)'
    r'(?!.*([.!?] \S|\belsewhere\b|\bon the mixer\b))';

RegExp _note(String rest) =>
    RegExp('$_sentence(?:$rest)', caseSensitive: false);

const _changed = 'This changed on the mixer. Open it again.';
const _changedMeanwhile = 'This changed on the mixer meanwhile. Check it.';
const _unread = 'The mixer was not read completely. Try again.';
const _notOffered = 'This mixer does not offer that.';
const _notOpen = 'This device may not change that.';
const _outdated = 'This is out of date. Open it again.';

/// Short notes of the engine by their form. The first one that fits counts.
final _notes = [
  (RegExp(r'^role "?\w+"?: '), _notOpen),
  (
    RegExp(r'\blocal (host|administrat)', caseSensitive: false),
    'That works only on the computer itself.',
  ),
  (
    _note(r'(?!.*another device).*\b(locked by|member locked|source locked)\b'),
    'Another device has locked this.',
  ),
  (
    _note(r'[^.]*\b((unavailable|access changed) or locked|locked or \w+)\b'),
    'Not possible now. It is locked, or not open to you.',
  ),
  (
    _note(r'[^.]*\bbusy\.?$'),
    'Another change is still running. Try again in a moment.',
  ),
  (
    _note(
      r'[^.]*\b(expired|review\w* .*already used|no longer match(es)?)\b[^.]*\.?$',
    ),
    _outdated,
  ),
  (
    _note(r'[^.]*\b(connection|access|client)\b[^.]*\bchanged\b'),
    'The connection or access changed. Try again.',
  ),
  (
    _note(
      r'[^.]*\bchanged (again |independently )?(during|while) '
      r'(writ|recall|replac|confirm|final|edit|tap|playback)',
    ),
    _changedMeanwhile,
  ),
  (
    _note(
      r'[^.]*\b(did not settle|unconfirmed|(?<!is )(?<!was )not confirmed|did not match)\b',
    ),
    'The mixer did not confirm that change.',
  ),
  (
    _note(r'.*\b(linked|pair(ed)?|stereo)\b.*\b(disagree|differ)\b'),
    'The linked channels have different settings. Check both.',
  ),
  (_note(r'.*\b(disagrees?|differs?|mismatch)\b'), _unread),
  (
    _note(
      r'[^.;]*\bchanged\b[^.;]*'
      r'(; (reopen|review|refresh|select|inspect)\b.*)?\.?$',
    ),
    _changed,
  ),
  (
    _note(r'[^.]*\b(not supported|unsupported|guarded [^.]* unavailable)\b'),
    _notOffered,
  ),
  (
    _note(
      r'(missing|incomplete|lost)\b[^.]*\.?$|'
      r'[^.]*\b(updates|stream|edit|move|operation|observation|comparison)\b'
      r'[^.]*\binterrupted\.?$',
    ),
    _unread,
  ),
  (
    _note(
      r'(unknown|unexpected|unrecogni[sz]ed|inconsistent|ambiguous|invalid'
      r'|stale|wrong [^.]* reply|expected|malformed|unusable|repeated|concurrent'
      r'|conflicting|duplicate)\b[^.]*\.?$',
    ),
    null,
  ),
  (
    _note(r'[^.]*\b(must (be|fit|not)|out of range|outside \S+)\b[^.]*\.?$'),
    'That value cannot be used. Check it.',
  ),
];

/// What a note says that has to reach the person, whatever else is in it.
String? engineWarning(String text) {
  final low = text.toLowerCase();
  if (const [
    'partly changed',
    'partially changed',
    'may be partial',
    'partial/uncertain',
  ].any(low.contains)) {
    return 'That did not finish. The mixer may be partly changed.';
  }
  return null;
}

String _key(String text) =>
    text.trim().toLowerCase().replaceFirst(RegExp(r'\.$'), '');

/// Whether [text] says something about the engine that means nothing to a
/// person at a mixer.
bool hasInnerWords(String text) =>
    _exact.containsKey(_key(text)) ||
    _inner.hasMatch(text) ||
    _notes.any((note) => note.$1.hasMatch(text));

/// What [text] means for a person. Null when only the engine knows.
String? withoutInnerWords(String text) {
  if (_exact[_key(text)] case final said?) return said;
  if (engineWarning(text) case final said?) return said;
  final low = text.toLowerCase();
  // A change that was sent comes before the reason why it is not known.
  final sent = _sent.any(low.contains);
  if (!sent) {
    for (final (form, said) in _notes) {
      if (form.hasMatch(text)) return said;
    }
  }
  for (final (words, said) in _said) {
    if (words.any(low.contains)) return said;
  }
  return null;
}

/// Words for a change that may have been made.
const _sent = [
  'uncertain',
  'without matching',
  'sent but',
  'receipt',
  'during write',
  'readback changed',
];

/// The first one that fits counts, so a change that may have been made comes
/// before the reason for it.
const _said = [
  (['scene file'], 'That scene file cannot be used here.'),
  (['already have taken effect'], 'This was sent before. Check the mixer.'),
  ([..._sent, 'unconfirmed'], 'The mixer did not confirm that change.'),
  (
    ['full mixer access', 'complete mixer scope', 'shared scope locked'],
    _notOpen,
  ),
  (
    ['access changed', 'access or', 'or access', '/access'],
    'The connection or access changed. Try again.',
  ),
  (
    [
      'for this provider',
      'by this provider',
      'this provider does not',
      'unsupported',
      'advertised',
      'does not offer',
    ],
    _notOffered,
  ),
  (
    [
      'invalid date',
      'invalid wi-fi',
      'invalid lan',
      'invalid scene name',
      'invalid group size',
      'invalid secret',
      'invalid browser address',
    ],
    'That value cannot be used. Check it.',
  ),
  (
    ['disconnected', 'client unavailable'],
    'The connection to the mixer was lost.',
  ),
  (
    [
      'readback',
      'reading',
      'roster',
      'hydrat',
      'waiting for',
      'verif',
      'incomplete',
      'inventory',
    ],
    _unread,
  ),
  (['expired'], _outdated),
  (
    ['ended', 'closed', 'not ready', 'epoch', 'session'],
    'The connection changed. Open this again.',
  ),
  (['changed'], _changed),
  (['unavailable'], 'That is not available now.'),
];
