import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../core/support_folder.dart';
import '../core/whole_file.dart';
import 'settings_values.dart';

/// The settings of a computer, in the one file that it always had.
///
/// A phone has a store of the system. Here the file is replaced as a whole, so
/// a crash or a full disk leaves the last one that was complete.
class SettingsFile extends SettingsValues {
  SettingsFile._();
  static final SettingsFile instance = SettingsFile._();

  static void use() {
    if (Platform.isLinux || Platform.isWindows) instance.useForAll();
  }

  /// What the user has to know about a file that could not be read, once.
  static String? takeNotice() {
    final notice = instance._notice;
    instance._notice = null;
    return notice;
  }

  String? _notice;

  /// Once all changes up to now are in the file, or have failed.
  static Future<void> settled() => instance._turn;

  /// Told of each change that was made through the newer interface.
  void Function()? onPlainChange;

  static const _name = 'shared_preferences';
  late String _folder;
  Map<String, Object> _saved = {};
  FileStat? _seen;

  /// Not yet in the file, the ones that are being written first.
  Map<String, Object?> _writing = const {}, _waiting = {};

  Future<void>? _opening;
  Future<bool>? _next;
  Future<void> _turn = Future.value();

  File get _file => File('$_folder/$_name.json');

  /// The file as it was at the last start.
  File get _copy => File('$_folder/$_name.copy.json');

  Future<void> _open() => _opening ??= _load().onError<Object>((error, stack) {
    // A file that cannot be read now is never written over.
    _opening = null;
    Error.throwWithStackTrace(error, stack);
  });

  Future<void> _load() async {
    _folder = await supportFolder();
    await _removeParts();
    if (!await _file.exists()) return;
    final bytes = await _file.readAsBytes();
    final found = _decode(bytes);
    if (found != null) {
      _saved = found;
      _seen = await _file.stat();
      unawaited(_keepCopy(bytes));
      return;
    }
    // Whoever knows how can still get something out of it.
    final now = DateTime.now().millisecondsSinceEpoch;
    await _file.rename('$_folder/$_name.damaged-$now.json');
    Map<String, Object>? before;
    try {
      before = _decode(await _copy.readAsBytes());
      if (before != null) await _replace(_saved = before);
    } on FileSystemException catch (error) {
      debugPrint('No copy of the settings: $error');
    }
    _notice = before == null
        ? 'The settings file was damaged and settings start new. Import a backup if you have one.'
        : 'The settings file was damaged. Settings are as at the last start. Check your latest changes.';
  }

  /// Null for a file that is damaged. An empty one is too.
  static Map<String, Object>? _decode(List<int> bytes) {
    try {
      final data = jsonDecode(utf8.decode(bytes));
      if (data is! Map) return null;
      return {
        for (final MapEntry(:key, :value) in data.entries)
          if (key is String && value is Object) key: value,
      };
    } on FormatException {
      return null;
    }
  }

  Future<void> _keepCopy(List<int> bytes) async {
    try {
      await writeWhole(_copy, bytes);
    } catch (error) {
      debugPrint('The settings have no copy: $error');
    }
  }

  /// Left by a write that never ended.
  Future<void> _removeParts() async {
    try {
      final old = DateTime.now().subtract(const Duration(days: 1));
      await for (final entry in Directory(_folder).list()) {
        if (entry is File &&
            entry.uri.pathSegments.last.startsWith('$_name.') &&
            entry.path.endsWith('.part') &&
            (await entry.stat()).modified.isBefore(old)) {
          await entry.delete();
        }
      }
    } catch (error) {
      debugPrint('Old parts of settings are still there: $error');
    }
  }

  Map<String, Object> get values => _with(_with(_saved, _writing), _waiting);

  static Map<String, Object> _with(
    Map<String, Object> values,
    Map<String, Object?> changes,
  ) => {
    for (final MapEntry(:key, :value) in values.entries)
      if (!changes.containsKey(key)) key: value,
    for (final MapEntry(:key, :value) in changes.entries) key: ?value,
  };

  /// The values of the newer interface, for the windows with one page.
  Map<String, Object> get plain => {
    for (final MapEntry(:key, :value) in values.entries)
      if (!key.startsWith(SettingsValues.prefix)) key: value,
  };

  @override
  Future<Map<String, Object>> read() async {
    await _open();
    try {
      if (!_same(await _file.stat())) {
        await (_turn = _turn.then((_) => _present()).then(
          (_) {},
          onError: (Object error) {
            debugPrint('The settings could not be read again: $error');
          },
        ));
      }
    } on FileSystemException catch (error) {
      debugPrint('The settings could not be read again: $error');
    }
    return values;
  }

  @override
  Future<bool> change(Map<String, Object?> changes) async {
    try {
      await _open();
    } catch (error) {
      debugPrint('The settings cannot be read: $error');
      return false;
    }
    if (changes.isEmpty) return true;
    _waiting.addAll(changes);
    final plain = changes.keys.any(
      (key) => !key.startsWith(SettingsValues.prefix),
    );
    if (plain) onPlainChange?.call();
    final saved = await _save();
    if (!saved && plain) onPlainChange?.call();
    return saved;
  }

  /// One write takes every change that was made before it begins.
  Future<bool> _save() {
    if (_next case final next?) return next;
    final next = _next = _turn.then((_) => _write());
    _turn = next.then((_) {});
    return next;
  }

  Future<bool> _write() async {
    _next = null;
    _writing = _waiting;
    _waiting = {};
    try {
      final next = _with(await _present(), _writing);
      await _replace(next);
      _saved = next;
      return true;
    } catch (error) {
      debugPrint('The settings could not be saved: $error');
      return false;
    } finally {
      _writing = const {};
    }
  }

  /// Whether the file is the one that was last read or written here.
  bool _same(FileStat found) {
    final seen = _seen;
    return found.type == FileSystemEntityType.notFound ||
        seen != null &&
            found.size == seen.size &&
            found.modified == seen.modified;
  }

  /// What is in the file, which the app may have changed in a second instance.
  Future<Map<String, Object>> _present() async {
    final found = await _file.stat();
    if (_same(found)) return _saved;
    final now = _decode(await _file.readAsBytes());
    if (now != null) {
      _saved = now;
      _seen = found;
    }
    return _saved;
  }

  Future<void> _replace(Map<String, Object> values) async {
    await writeWhole(_file, utf8.encode(jsonEncode(values)));
    _seen = await _file.stat();
  }
}
