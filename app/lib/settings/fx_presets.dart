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
  Future<List<FxPreset>> load() async {
    final prefs = await SharedPreferences.getInstance();
    final raw = prefs.getString(_key);
    if (raw == null) return [];
    if (raw.length > 2000000) {
      throw const FormatException('FX library too large.');
    }
    final json = jsonDecode(raw);
    if (json is! Map || json['version'] != 1 || json['presets'] is! List) {
      throw const FormatException('Invalid FX preset library.');
    }
    final rows = (json['presets'] as List).map((row) {
      if (row is! Map<String, dynamic>) {
        throw const FormatException('Invalid FX preset library entry.');
      }
      return FxPreset.fromJson(row);
    }).toList();
    if (_overfull(rows)) {
      throw const FormatException('Duplicate or excessive FX presets.');
    }
    return rows;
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
      final rows = await load();
      change(rows);
      for (final row in rows) {
        FxPreset.fromJson(row.toJson());
      }
      if (_overfull(rows)) {
        throw StateError(

          'A preset with this name already exists or the library is full.',
        );
      }
      final encoded = jsonEncode({
        'version': 1,
        'presets': rows.map((row) => row.toJson()).toList(),
      });
      if (encoded.length > 2000000) throw StateError('FX library is full.');
      if (check) return;
      final prefs = await SharedPreferences.getInstance();
      if (!await prefs.setString(_key, encoded)) {
        throw StateError('Could not save the FX preset library.');
      }
    });
    _tail = next.then((_) {}, onError: (Object _) {});
    return next;
  }
}
