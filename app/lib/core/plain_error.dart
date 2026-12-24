import 'inner_words.dart';
import 'plain_key.dart';

/// A failure as one short sentence for the operator. Raw exception text and
/// addresses inside it never reach the screen; sentences written by the app
/// are kept.
String plainError(Object? error, {String fallback = 'That did not work.'}) {
  var text = switch (error) {
    null => '',
    final StateError error => error.message,
    final String text => text,
    _ => '$error',
  }.trim();
  text = text.replaceFirst(
    RegExp(
      r'^(Exception|Bad state|StateError|Error|Invalid argument\(s\)|Unsupported operation): ',
    ),
    '',
  );
  text = withoutDriver(text);
  // Holds the name that the mixer sent, whatever that is.
  if (_unsupported.hasMatch(text)) return text;
  final low = text.toLowerCase();
  bool has(List<String> words) => words.any(low.contains);
  if (low.startsWith('no reply')) {
    return 'The mixer did not answer. Check that it is on, that this device '
        'is on the same Wi-Fi, and that the address is right.';
  }
  if (low.contains('too many devices')) {
    return 'There is no room for another device. Remove one under Joined '
        'devices on the computer.';
  }
  if (has(const ['remote access disabled'])) return accessOff;
  if (has(const ['handshakeexception', 'certificate'])) {
    return 'Something else answered at that address.';
  }
  if (has(const ['network is unreachable', 'errno = 101', 'network is down'])) {
    return 'This device is not on a network.';
  }
  if (has(const ['failed host lookup', 'no address found'])) {
    return 'That address was not found on this network.';
  }
  if (has(const [
    'connection refused',
    'no route to host',
    'host is down',
    'errno = 111',
    'errno = 113',
  ])) {
    return 'Nothing answered at that address.';
  }
  if (has(const ['timed out', 'timeoutexception', 'timeout'])) {
    return 'There was no answer in time.';
  }
  if (has(const [
    'connection reset',
    'broken pipe',
    'connection closed',
    'websocket',
    'socketexception',
  ])) {
    return 'The connection was lost.';
  }
  if (_unconfirmed(low)) return notConfirmed;
  if (has(const ['permission denied', 'errno = 13'])) {
    return 'This device did not allow it.';
  }
  if (has(const ['no space left', 'errno = 28'])) {
    return 'There is no storage space left.';
  }
  if (has(const ['formatexception', 'filesystemexception', 'pathnotfound'])) {
    return 'The file could not be read.';
  }
  if (hasInnerWords(text)) return withoutInnerWords(text) ?? fallback;
  text = plainKeys(text);
  return _readable(text) ? text : engineWarning(text) ?? fallback;
}

/// [what] failed, with the reason when it says something to a person. [what]
/// is a sentence of its own.
String failed(String what, Object? error) {
  final reason = plainError(error, fallback: '');
  return reason.isEmpty ? '$what Try again.' : '$what $reason';
}

/// The other computer takes no devices.
const accessOff =
    'Access is turned off on that computer. Open Add device there.';

final _unsupported = RegExp(r'^.{1,120} is not a supported .{1,30} model\.$');

/// A change was sent and the mixer still shows another value.
const notConfirmed = 'The mixer did not confirm that change.';

bool _unconfirmed(String low) =>
    low.contains('not confirmed. check the mixer') ||
    low.contains(' unconfirmed at /');

/// Sentences of the app start like one and hold no code.
bool _readable(String text) =>
    text.isNotEmpty &&
    text.length <= 160 &&
    RegExp('^[A-Z0-9"“]').hasMatch(text) &&
    !RegExp(
      r'[{}<>]|::|\w+(Exception|Error)\b|\berrno\b|\bos error\b|\bHTTP \d|\bnull\b|\b\w+_\w+\b|\n'
      r'|(^|\s)/[a-z]+/\d',
    ).hasMatch(text);

/// Whether [error] means that nothing answers on the network.
bool noAnswer(Object? error) => const {
  'Nothing answered at that address.',
  'There was no answer in time.',
  'The connection was lost.',
}.contains(plainError(error));

/// Text of a program, the address of a setting or its field name.
final _raw = RegExp(
  r'\w+Exception\b|\berrno\b|\bos error\b|::|^Bad state|(?<=^|\s)/[a-z]+/\d'
  r'|^[a-z0-9]+_\w+ (is not available offline|cannot be changed|is not a )',
);

/// The engine starts its own notes like this, and never one with a name.
final _note = RegExp(
  r'^(snapshot|scene (capture|value)|link settings?|fx (slot|param)|library'
  r'|unknown|invalid|param|routing|input (route|links)|output EQ|desk'
  r'|monitor|mute-group|stereo (link|return)|setting) ',
);

/// Keeps what the app wrote about a failure and replaces raw error text
/// after it. [engine] is false for a sentence of the app, which may hold a name
/// that somebody typed.
String plainMessage(String message, {bool engine = true}) {
  if (_unconfirmed(message.toLowerCase())) return notConfirmed;
  final raw = _raw.firstMatch(message);
  if (raw == null) {
    if (engine) {
      message = withoutDriver(message);
      if (hasInnerWords(message) || _note.hasMatch(message)) {
        return withoutInnerWords(message) ?? 'That did not work. Try again.';
      }
    }
    return plainKeys(message);
  }
  final cut = message.lastIndexOf(RegExp('[:.] '), raw.start);
  final said = cut > 0 ? message.substring(0, cut) : '';
  return _readable(said)
      ? '$said. ${plainError(message)}'
      : plainError(message);
}
