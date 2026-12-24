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
  r'|^(invalid|missing|duplicate|unexpected|incomplete|extra|unsupported)\b'
  r'[\w /-]*\b(request|review|operation|ids?|fields?|keys?|path|selector|order'
  r'|baseline|readings?|preview|count|contribution|step|action|selection'
  r'|pair|control|mapping|source|target|response|frame|level)\b',
  caseSensitive: false,
);

/// The engine tells its own screens what to press. Here it has other names.
const _exact = {
  'pull again': 'Main changed',
  'compare again': 'The mixer changed',
  'the mixer changed since the comparison. compare again':
      'The mixer changed. Open the show again.',
  'check input paths and compare again': 'Check input paths',
};

String _key(String text) =>
    text.trim().toLowerCase().replaceFirst(RegExp(r'\.$'), '');

/// Whether [text] says something about the engine that means nothing to a
/// person at a mixer.
bool hasInnerWords(String text) =>
    _exact.containsKey(_key(text)) || _inner.hasMatch(text);

/// What [text] means for a person. Null when only the engine knows.
String? withoutInnerWords(String text) {
  if (_exact[_key(text)] case final said?) return said;
  final low = text.toLowerCase();
  for (final (words, said) in _said) {
    if (words.any(low.contains)) return said;
  }
  return null;
}

/// The first one that fits counts, so a change that may have been made comes
/// before the reason for it.
const _said = [
  (['scene file'], 'That scene file cannot be used here.'),
  (
    ['partly changed', 'partial'],
    'That did not finish. The mixer may be partly changed.',
  ),
  (['already have taken effect'], 'This was sent before. Check the mixer.'),
  (
    [
      'uncertain',
      'unconfirmed',
      'without matching',
      'sent but',
      'receipt',
      'during write',
      'readback changed',
    ],
    'The mixer did not confirm that change.',
  ),
  (
    ['full mixer access', 'complete mixer scope', 'shared scope locked'],
    'This device may not change that.',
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
    'This mixer does not offer that.',
  ),
  (
    ['disconnected', 'client unavailable'],
    'The connection to the mixer was lost.',
  ),
  (
    ['readback', 'reading', 'roster', 'hydrat'],
    'The mixer was not read completely. Try again.',
  ),
  (
    ['changed', 'expired', 'ended', 'closed', 'not ready', 'epoch', 'session'],
    'The connection changed. Open this again.',
  ),
];
