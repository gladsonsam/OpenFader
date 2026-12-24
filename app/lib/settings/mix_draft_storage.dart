import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../core/mix_draft.dart';

/// One device-local document. Order reads, saves and discard across store
/// replacement. A newer or damaged record blocks ordinary overwrites.
final class MixDraftStorage {
  static const _key = 'openfader.mixDraft.v1';
  static const _limit = 512 * 1024;
  static Future<void> _tail = Future.value();
  int _revision = 0;
  bool _ready = false;
  String? _previous;

  Future<T> _ordered<T>(Future<T> Function(SharedPreferencesAsync) work) {
    final result = _tail.then((_) => work(SharedPreferencesAsync()));
    _tail = result.then<void>((_) {}, onError: (_) {});
    return result;
  }

  Future<String?> _raw(SharedPreferencesAsync prefs) async {
    final data = await prefs.getString(_key);
    if (data == null && await prefs.containsKey(_key) ||
        data != null &&
            (data.length > _limit || utf8.encode(data).length > _limit)) {
      throw const FormatException('The saved draft cannot be read.');
    }
    return data;
  }

  Future<MixDraft?> load() => _ordered((prefs) async {
    final raw = await _raw(prefs);
    final draft = raw == null
        ? null
        : MixDraftDocument.restore(jsonDecode(raw));
    if (raw != null && draft == null) {
      throw const FormatException('The saved draft cannot be read.');
    }
    _previous = raw;
    _ready = true;
    return draft;
  });

  /// Only a reset of the app removes one that cannot be read.
  Future<void> clear() {
    _revision++;
    return _ordered((prefs) async {
      await prefs.remove(_key);
      _previous = null;
      _ready = true;
    });
  }

  Future<void> save(MixDraft? draft) {
    final revision = ++_revision;
    return _ordered((prefs) async {
      // Coalesce slider edits while the platform is still saving.
      if (revision != _revision) return;
      if (!_ready || await _raw(prefs) != _previous) {
        throw StateError('Draft changed');
      }
      if (revision != _revision) return;
      final raw = draft == null ? null : jsonEncode(draft.detachedDocument());
      if (raw == _previous) return;
      if (raw == null) {
        await prefs.remove(_key);
      } else {
        if (raw.length > _limit || utf8.encode(raw).length > _limit) {
          throw StateError('Draft too large');
        }
        await prefs.setString(_key, raw);
      }
      if (await _raw(prefs) != raw) throw StateError('The draft was not saved. Try again.');
      _previous = raw;
    });
  }
}
