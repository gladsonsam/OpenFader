import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart' show debugPrint, listEquals;
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:window_manager/window_manager.dart';

import '../boot/desktop_host.dart';
import '../settings/mixer_scopes.dart';
import '../settings/prefs.dart';
import '../settings/settings_file_io.dart';
import '../settings/settings_values.dart';
import 'page_window_ask.dart';

const _flag = '--page-window';
const _portFlag = '--port=';
const _tokenName = 'OPENFADER_PAGE_TOKEN';
const _patience = Duration(seconds: 30);

/// Which page is open is a matter of each window.
const _pageKey = '${MixerScopes.selectionKey}.';

/// In front of a key that was saved through the newer interface.
const _plain = 'plain:';

/// Whether every window has the same value for [key].
bool _shared(String key) =>
    !key.startsWith(_pageKey) &&
    !key.startsWith('desktop.') &&
    !key.startsWith('remote_server_device_') &&
    !key.startsWith('remote_server_sign_in_');

/// The limits of this device are only changed in the main window.
bool _writable(String key) =>
    _shared(key) && !key.startsWith('openfader.access');

bool _same(Object? a, Object? b) =>
    a is List && b is List ? listEquals(a, b) : a == b;

Map<String, Object?>? _read(String line) {
  try {
    final data = jsonDecode(line);
    return data is Map<String, Object?> ? data : null;
  } on FormatException {
    return null;
  }
}

/// The values of a message, without what is no setting.
Map<String, Object> _values(Object? data) => {
  if (data is Map)
    for (final MapEntry(:key, :value) in data.entries)
      if (key is String && value != null) key: value,
};

Iterable<String> _keys(Object? data) =>
    data is List ? data.whereType<String>() : const [];

/// The main window's side of windows with one page each.
///
/// Every window is a process of its own that joins the same local host. The
/// settings file has one writer, the main window: the others get the settings
/// from here and send their changes back.
class PageWindows {
  PageWindows({required this.onAsked}) {
    PrefsService.instance.addListener(_send);
    SettingsFile.instance.onPlainChange = _send;
  }

  /// A sandboxed app may not start itself again.
  static bool get supported => Platform.isLinux || Platform.isWindows;

  final void Function(PageWindowAsk ask) onAsked;
  Future<ServerSocket>? _listening;
  SharedPreferences? _prefs;
  bool _disposed = false;

  /// The page of each window that was started and has not joined, by its token.
  final _expected = <String, ({String page, String scope})>{};
  final _windows = <_PageWindow>{};

  Future<void> open(String page, String scope) async {
    final server = await (_listening ??= _listen());
    if (_disposed) return;
    final random = Random.secure();
    final token = base64Url.encode([
      for (var i = 0; i < 32; i++) random.nextInt(256),
    ]);
    _expected[token] = (page: page, scope: scope);
    try {
      await Process.start(
        Platform.resolvedExecutable,
        [_flag, '$_portFlag${server.port}'],
        environment: {_tokenName: token},
        mode: ProcessStartMode.detached,
      );
    } catch (_) {
      _expected.remove(token);
      rethrow;
    }
    Timer(_patience, () => _expected.remove(token));
  }

  Future<ServerSocket> _listen() async {
    try {
      _prefs = await SharedPreferences.getInstance();
      final server = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      if (_disposed) {
        await server.close();
      } else {
        server.listen(_welcome);
      }
      return server;
    } catch (_) {
      _listening = null;
      rethrow;
    }
  }

  void _welcome(Socket socket) {
    _PageWindow? window;
    final limit = Timer(_patience, socket.destroy);
    // A window that closes while it is sent something is not an error.
    socket.done.ignore();
    void ended() {
      limit.cancel();
      _windows.remove(window);
      socket.destroy();
    }

    utf8.decoder
        .bind(socket)
        .transform(const LineSplitter())
        .listen(
          (line) {
            final message = _read(line);
            if (window case final window?) {
              if (message != null) _take(window, message);
              return;
            }
            final wanted = _expected.remove(message?['token']);
            if (wanted == null || _disposed) return socket.destroy();
            limit.cancel();
            final settings = _settings();
            final joined = window = _PageWindow(socket, settings);
            _windows.add(joined);
            joined.send({
              'all': {...settings, '$_pageKey${wanted.scope}': wanted.page},
            });
          },
          onError: (Object _) => ended(),
          onDone: ended,
          cancelOnError: true,
        );
  }

  Map<String, Object> _settings() {
    final prefs = _prefs!;
    return {
      for (final key in prefs.getKeys())
        if (_shared(key)) key: ?prefs.get(key),
      for (final MapEntry(:key, :value) in SettingsFile.instance.plain.entries)
        '$_plain$key': value,
    };
  }

  void _send() {
    if (_windows.isEmpty) return;
    final now = _settings();
    for (final window in _windows) {
      window.update(now);
    }
  }

  void _take(_PageWindow window, Map<String, Object?> message) {
    final prefs = _prefs!;
    final changed = <String>{};
    final saving = <Future<bool>>[];
    final seen = message['seen'];
    bool crossed(String key) => window.crossed(key, seen is int ? seen : 0);
    for (final MapEntry(:key, :value) in _values(message['set']).entries) {
      if (!_writable(key)) continue;
      final save = switch (value) {
        _ when key.startsWith(_plain) => SettingsFile.instance.change({
          key.substring(_plain.length): value,
        }),
        final bool value => prefs.setBool(key, value),
        final int value => prefs.setInt(key, value),
        final double value => prefs.setDouble(key, value),
        final String value => prefs.setString(key, value),
        final List<Object?> value => prefs.setStringList(key, [
          ...value.whereType<String>(),
        ]),
        _ => null,
      };
      if (save == null) continue;
      saving.add(save);
      if (!crossed(key)) window.sent[key] = value;
      changed.add(key);
    }
    for (final key in _keys(message['gone'])) {
      if (!_writable(key)) continue;
      saving.add(
        key.startsWith(_plain)
            ? SettingsFile.instance.change({key.substring(_plain.length): null})
            : prefs.remove(key),
      );
      if (!crossed(key)) window.sent.remove(key);
      changed.add(key);
    }
    if (message['id'] case final int id) {
      unawaited(_saved(window, id, saving));
    }
    if (changed.isNotEmpty) {
      // Tells the other windows too.
      PrefsService.instance.changedOutside(changed);
    }
    if (PageWindowAsk.read(message['show']) case final ask?) onAsked(ask);
  }

  /// A change that could not be saved is taken back in every window. The one
  /// that made it is told after that.
  Future<void> _saved(
    _PageWindow window,
    int id,
    List<Future<bool>> saving,
  ) async {
    var saved = false;
    try {
      saved = !(await Future.wait(saving)).contains(false);
    } catch (error) {
      debugPrint('Could not save a change of a page window: $error');
    }
    try {
      if (!saved) {
        final prefs = _prefs!;
        await prefs.reload();
        PrefsService.instance.changedOutside(prefs.getKeys());
      }
    } finally {
      if (_windows.contains(window)) {
        window.send({'answers': id, 'saved': saved});
      }
    }
  }

  void closeAll() {
    _expected.clear();
    for (final window in [..._windows]) {
      window.socket.destroy();
    }
    _windows.clear();
  }

  void dispose() {
    _disposed = true;
    PrefsService.instance.removeListener(_send);
    if (SettingsFile.instance.onPlainChange == _send) {
      SettingsFile.instance.onPlainChange = null;
    }
    closeAll();
    unawaited(
      _listening?.then<void>(
        (server) async => await server.close(),
        onError: (Object _) {},
      ),
    );
  }
}

class _PageWindow {
  final Socket socket;

  /// The settings as this window has them.
  final Map<String, Object> sent;
  _PageWindow(this.socket, Map<String, Object> settings) : sent = {...settings};

  int _updates = 0;

  /// The last update that each setting was in.
  final _updated = <String, int>{};

  /// Whether this window changed [key] before it had the last update of it. It
  /// then has that older value, and needs the one that counts once more.
  bool crossed(String key, int seen) => (_updated[key] ?? 0) > seen;

  void send(Map<String, Object?> message) =>
      socket.write('${jsonEncode(message)}\n');

  void update(Map<String, Object> now) {
    final set = {
      for (final MapEntry(:key, :value) in now.entries)
        if (!_same(sent[key], value)) key: value,
    };
    final gone = [
      for (final key in sent.keys)
        if (!now.containsKey(key)) key,
    ];
    if (set.isEmpty && gone.isEmpty) return;
    sent.addAll(set);
    gone.forEach(sent.remove);
    _updates++;
    for (final key in [...set.keys, ...gone]) {
      _updated[key] = _updates;
    }
    send({'set': set, 'gone': gone});
  }
}

/// A page window's side. It ends with the main window.
class PageWindowLink {
  PageWindowLink._(this._socket);
  final Socket _socket;
  late final _SettingsFromMain _store;

  static bool asked(List<String> arguments) => arguments.contains(_flag);

  /// Before anything reads a setting.
  static Future<PageWindowLink> join(List<String> arguments) async {
    try {
      final port = arguments
          .where((argument) => argument.startsWith(_portFlag))
          .map((argument) => int.parse(argument.substring(_portFlag.length)))
          .single;
      final socket = await Socket.connect(
        InternetAddress.loopbackIPv4,
        port,
      ).timeout(_patience);
      final link = PageWindowLink._(socket);
      await link._start().timeout(_patience);
      return link;
    } catch (error) {
      debugPrint('This page window has no main window: $error');
      exit(1);
    }
  }

  Future<void> _start() async {
    final ready = Completer<void>();
    _socket.done.ignore();
    utf8.decoder
        .bind(_socket)
        .transform(const LineSplitter())
        .listen(
          (line) {
            final message = _read(line);
            if (message == null) return;
            if (ready.isCompleted) {
              unawaited(_changed(message));
              return;
            }
            _store = _SettingsFromMain(_values(message['all']), _write);
            _store.useForAll();
            ready.complete();
          },
          onError: (Object _) => exit(0),
          onDone: () => exit(0),
          cancelOnError: true,
        );
    _write({'token': Platform.environment[_tokenName]});
    await ready.future;
    DesktopHost.joinOnly = true;
    const MethodChannel('openfader/desktop').setMethodCallHandler((call) async {
      if (call.method == 'requestClose' || call.method == 'requestQuit') {
        await _close();
      }
    });
    try {
      WindowManager.instance.getCurrent()?.minimumSize = const Size(
        360,
        420,
      ).toNative();
    } catch (error) {
      debugPrint('The window keeps no least size: $error');
    }
  }

  Future<void> _close() async {
    try {
      // The last change is still on its way.
      await _socket.flush().timeout(const Duration(seconds: 1));
    } catch (_) {
      // The main window is gone.
    }
    exit(0);
  }

  void _write(Map<String, Object?> message) =>
      _socket.write('${jsonEncode(message)}\n');

  Future<void> _changed(Map<String, Object?> message) async {
    if (message['answers'] case final int id) {
      _store.answered(id, message['saved'] == true);
      return;
    }
    final set = _values(message['set']);
    final gone = {..._keys(message['gone'])};
    _store.take(set, gone);
    final prefs = await SharedPreferences.getInstance();
    await prefs.reload();
    PrefsService.instance.changedOutside({...set.keys, ...gone});
  }

  /// Shows something in the main window.
  void ask(PageWindowAsk ask) => _write({'show': ask.toJson()});

  void showTitle(String title) {
    try {
      WindowManager.instance.getCurrent()?.title = title;
    } catch (error) {
      debugPrint('The window keeps its title: $error');
    }
  }
}

/// The settings of the main window, in place of the file.
class _SettingsFromMain extends SettingsValues {
  _SettingsFromMain(Map<String, Object> settings, this._write)
    : _values = {
        for (final MapEntry(:key, :value) in settings.entries)
          _stored(key): value,
      };

  final Map<String, Object> _values;
  final void Function(Map<String, Object?> message) _write;

  /// Changes that the main window has not saved yet.
  final _saving = <int, Completer<bool>>{};
  int _changes = 0, _updates = 0;

  void answered(int id, bool saved) => _saving.remove(id)?.complete(saved);

  void take(Map<String, Object> set, Set<String> gone) {
    _updates++;
    for (final MapEntry(:key, :value) in set.entries) {
      _values[_stored(key)] = value;
    }
    for (final key in gone) {
      _values.remove(_stored(key));
    }
  }

  static String _stored(String name) => name.startsWith(_plain)
      ? name.substring(_plain.length)
      : '${SettingsValues.prefix}$name';

  static String _name(String key) => key.startsWith(SettingsValues.prefix)
      ? key.substring(SettingsValues.prefix.length)
      : '$_plain$key';

  @override
  Future<Map<String, Object>> read() async => {..._values};

  @override
  Future<bool> change(Map<String, Object?> changes) async {
    final set = <String, Object>{};
    final gone = <String>[];
    for (final MapEntry(:key, :value) in changes.entries) {
      final name = _name(key);
      if (!_shared(name)) continue;
      if (!_writable(name)) return false;
      value == null ? gone.add(name) : set[name] = value;
    }
    for (final MapEntry(:key, :value) in changes.entries) {
      value == null ? _values.remove(key) : _values[key] = value;
    }
    if (set.isEmpty && gone.isEmpty) return true;
    final id = ++_changes;
    final saving = _saving[id] = Completer<bool>();
    _write({'id': id, 'seen': _updates, 'set': set, 'gone': gone});
    return saving.future;
  }
}
