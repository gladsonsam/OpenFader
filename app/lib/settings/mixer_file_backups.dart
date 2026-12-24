import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../core/mixer_file.dart';

/// The settings from before the last imports of mixer files. They stay on this
/// device, so that they are still there after the app was closed.
final class MixerFileBackups {
  static const _key = 'openfader.mixerFileBackups.v1';
  static const _kept = 5;
  static Future<void> _tail = Future.value();

  static Future<T> _ordered<T>(
    Future<T> Function(SharedPreferencesAsync prefs) work,
  ) {
    final result = _tail.then((_) => work(SharedPreferencesAsync()));
    _tail = result.then<void>((_) {}, onError: (_) {});
    return result;
  }

  static Future<List<MixerFileBackup>> _read(
    SharedPreferencesAsync prefs,
  ) async {
    final raw = await prefs.getString(_key);
    if (raw == null) return const [];
    try {
      final rows = jsonDecode(raw);
      return [
        if (rows is List)
          for (final row in rows) ?MixerFileBackup.parse(row),
      ];
    } on FormatException {
      return const [];
    }
  }

  static Future<List<MixerFileBackup>> _write(
    SharedPreferencesAsync prefs,
    List<MixerFileBackup> rows,
  ) async {
    await prefs.setString(_key, jsonEncode(rows));
    return List.unmodifiable(rows);
  }

  /// Newest first.
  static Future<List<MixerFileBackup>> load() => _ordered(_read);

  /// Keeps [backup], in the place of an earlier one with the same ID.
  static Future<List<MixerFileBackup>> keep(MixerFileBackup backup) =>
      _ordered((prefs) async {
        final others = [
          for (final row in await _read(prefs))
            if (row.id != backup.id) row,
        ];
        return _write(prefs, [backup, ...others].take(_kept).toList());
      });

  static Future<List<MixerFileBackup>> remove(String id) =>
      _ordered((prefs) async {
        return _write(prefs, [
          for (final row in await _read(prefs))
            if (row.id != id) row,
        ]);
      });
}
