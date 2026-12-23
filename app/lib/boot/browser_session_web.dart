import 'dart:js_interop';

@JS('window.location.reload')
external void _reload();

@JS('window.location.hash')
external String get _hash;

@JS('window.history.replaceState')
external void _replaceState(JSAny? state, String title, String url);

void reloadBrowserSession() => _reload();

/// The one-time secret of the code that opened this page, or null. It is taken
/// out of the address, so it is not in a bookmark or in the history.
String? takeBrowserJoinSecret() {
  const start = '#join=';
  final hash = _hash;
  if (!hash.startsWith(start)) return null;
  _replaceState(null, '', '/');
  return hash.substring(start.length);
}
