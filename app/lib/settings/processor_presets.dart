// Device library for processor presets, over SharedPreferences and behind
// the pure contracts in `lib/core/processor_presets.dart`.
//
// - Empty until the user saves; no factory presets are invented.
// - Reads and writes throw on persistence or corruption errors; corruption
//   is never silently emptied or overwritten. A single preset that cannot be
//   read is left out, and written back as it is with every change.
// - `save` upserts by id and rejects duplicate names in the same scope
//   (trimmed, case-insensitive).
// - Concurrent mutations are serialized; every write awaits `setString`.
library;

import 'dart:async';

import 'package:shared_preferences/shared_preferences.dart';

import '../core/processor_presets.dart';
import 'beside.dart';

class ProcessorPresetLibrary {
  ProcessorPresetLibrary();

  // Serializes concurrent mutations so two saves, renames, or deletes
  // cannot interleave a load-modify-write cycle. Failures do not break it.
  Future<void> _tail = Future.value();

  Future<T> _serialized<T>(Future<T> Function() work) {
    final next = _tail.then((_) => work());
    _tail = next.then((_) {}, onError: (_) {});
    return next;
  }

  static String _scopeKey(ProcessorPreset preset) =>
      '${preset.driver}\x00${preset.family}\x00${preset.kind.wire}';

  static bool _sameName(String a, String b) =>
      a.trim().toLowerCase() == b.trim().toLowerCase();

  /// Loads every stored preset. Throws on persistence or corruption
  /// errors; returns `[]` only when nothing was ever stored.
  Future<List<ProcessorPreset>> load() async =>
      List.unmodifiable((await loadStored()).items);

  Future<StoredPresets<ProcessorPreset>> loadStored() async =>
      _read(await SharedPreferences.getInstance());

  static StoredPresets<ProcessorPreset> _read(SharedPreferences prefs) =>
      readStored(
        decodeProcessorPresetRows(prefs.getString(kProcessorPresetStorageKey)),
        (row) => ProcessorPreset.fromJson(row as Map<String, dynamic>),
        (items) => {for (final item in items) item.id}.length == items.length,
      );

  /// The app may be open in a second window, which has saved presets too.
  static Future<SharedPreferences> _latest() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.reload();
    return prefs;
  }

  /// Insert or replace [preset] by id. Rejects duplicate display names in
  /// the same scope with [StateError].
  Future<void> save(ProcessorPreset preset) {
    return _serialized(() async {
      if (preset.isFactory || preset.id.startsWith('factory:')) {
        throw StateError('Factory presets cannot be saved over.');
      }
      final nameError = validateProcessorPresetName(preset.name);
      if (nameError != null) throw StateError(nameError);
      // Re-validate through the strict codec so hand-built presets can
      // never persist unknown fields or bad primitives.
      final canonical = ProcessorPreset.fromJson(preset.toJson()).copyWith();
      final prefs = await _latest();
      final (items: current, :unread) = _read(prefs);
      final scope = _scopeKey(canonical);
      for (final other in current) {
        if (other.id != canonical.id &&
            _scopeKey(other) == scope &&
            _sameName(other.name, canonical.name)) {
          throw StateError('A preset with this name already exists.');
        }
      }
      final next = <ProcessorPreset>[
        for (final other in current)
          if (other.id != canonical.id) other,
        canonical,
      ];
      await _persist(prefs, next, unread);
    });
  }

  /// Adds presets of a file beside the present ones. With [check] nothing is
  /// written. Throws when there is no room for all of them.
  Future<void> addAll(List<ProcessorPreset> added, {bool check = false}) {
    return _serialized(() async {
      final prefs = await _latest();
      final (:items, :unread) = _read(prefs);
      final next = besideOwn(
        items,
        added,
        toJson: (preset) => preset.toJson(),
        fromJson: ProcessorPreset.fromJson,
        scope: _scopeKey,
      );
      check
          ? encodeProcessorPresets(next, unread)
          : await _persist(prefs, next, unread);
    });
  }

  /// Rename preset [id] to [name]. Throws [StateError] when the id is
  /// unknown, the name is invalid, or the scope already uses it.
  Future<void> rename(String id, String name) {
    return _serialized(() async {
      final nameError = validateProcessorPresetName(name);
      if (nameError != null) throw StateError(nameError);
      final trimmed = name.trim();
      final prefs = await _latest();
      final (items: current, :unread) = _read(prefs);
      final target = current.where((preset) => preset.id == id).firstOrNull;
      if (target == null) throw StateError('Preset not found.');
      final scope = _scopeKey(target);
      for (final other in current) {
        if (other.id != id &&
            _scopeKey(other) == scope &&
            _sameName(other.name, trimmed)) {
          throw StateError('A preset with this name already exists.');
        }
      }
      final next = <ProcessorPreset>[
        for (final preset in current)
          if (preset.id == id)
            preset.copyWith(name: trimmed, updatedAt: DateTime.now())
          else
            preset,
      ];
      await _persist(prefs, next, unread);
    });
  }

  /// Delete preset [id]; no-op when unknown.
  Future<void> delete(String id) {
    return _serialized(() async {
      final prefs = await _latest();
      final (items: current, :unread) = _read(prefs);
      if (!current.any((preset) => preset.id == id)) return;
      await _persist(
        prefs,
        [
          for (final preset in current)
            if (preset.id != id) preset
        ],
        unread,
      );
    });
  }

  /// Remove every stored preset (Settings full reset).
  Future<void> clear() {
    return _serialized(() async {
      final prefs = await SharedPreferences.getInstance();
      if (!await prefs.remove(kProcessorPresetStorageKey)) {
        await prefs.reload();
        throw StateError('Processor presets could not be cleared.');
      }
    });
  }

  Future<void> _persist(
    SharedPreferences prefs,
    List<ProcessorPreset> presets,
    List<Object?> unread,
  ) async {
    final raw = encodeProcessorPresets(presets, unread);
    if (!await prefs.setString(kProcessorPresetStorageKey, raw)) {
      await prefs.reload();
      throw StateError('Processor presets could not be saved.');
    }
  }
}
