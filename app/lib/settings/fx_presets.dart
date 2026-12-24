import 'dart:async';
import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../core/fx_presets.dart';
import 'beside.dart';

/// Local device library. Mutations are serialized across all store instances;
/// malformed persisted data is reported and never silently replaced.
class FxPresetLibrary {
  static const _key = 'openfader.fx-presets.v1';
  static Future<void> _tail = Future.value();
  Future<List<FxPreset>> load() async => (await loadStored()).items;

  Future<StoredPresets<FxPreset>> loadStored() async {
    final prefs = await SharedPreferences.getInstance();
    final raw = prefs.getString(_key);
    if (raw == null) return (items: <FxPreset>[], unread: const []);
    if (raw.length > 2000000) {
      throw const FormatException('The saved FX presets cannot be read.');
    }
    final json = jsonDecode(raw);
    if (json is! Map || json['version'] != 1 || json['presets'] is! List) {
      throw const FormatException('The saved FX presets cannot be read.');
    }
    return readStored(
      json['presets'] as List,
      (row) => FxPreset.fromJson(row as Map<String, dynamic>),
      (rows) => !_overfull(rows),
    );
  }

  static bool _overfull(List<FxPreset> rows) =>
      rows.length > 1000 ||
      rows.map((r) => r.id).toSet().length != rows.length ||
      rows
              .map((r) => '${r.driver}\x00${r.name.trim().toLowerCase()}')
              .toSet()
              .length !=
          rows.length;

  /// Adds presets of a file beside the present ones.
  Future<void> addAll(List<FxPreset> added, {bool check = false}) =>
      mutate((rows) {
        final all = besideOwn(
          rows,
          added,
          toJson: (preset) => preset.toJson(),
          fromJson: (row) => FxPreset.fromJson(row),
          scope: (preset) => preset.driver,
        );
        rows
          ..clear()
          ..addAll(all);
      }, check: check);

  /// With [check] nothing is written.
  Future<void> mutate(
    void Function(List<FxPreset>) change, {
    bool check = false,
  }) {
    final next = _tail.then((_) async {
      // The app may be open in a second window.
      await (await SharedPreferences.getInstance()).reload();
      final (items: rows, :unread) = await loadStored();
      change(rows);
      for (final row in rows) {
        FxPreset.fromJson(row.toJson());
      }
      if (_overfull(rows) || rows.length + unread.length > 1000) {
        throw StateError(

          'This name is taken, or there is no more room.',
        );
      }
      final encoded = jsonEncode({
        'version': 1,
        'presets': [for (final row in rows) row.toJson(), ...unread],
      });
      if (encoded.length > 2000000) {
        throw StateError(
          'There is no more room for FX presets. Delete some first.',
        );
      }
      if (check) return;
      final prefs = await SharedPreferences.getInstance();
      if (!await prefs.setString(_key, encoded)) {
        // The list goes back to what is really stored.
        await prefs.reload();
        throw StateError('The FX preset was not saved. Try again.');
      }
    });
    _tail = next.then((_) {}, onError: (Object _) {});
    return next;
  }
}
