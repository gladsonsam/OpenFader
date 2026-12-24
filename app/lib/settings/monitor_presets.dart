import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../core/file_dialog.dart';
import '../core/monitor_preset.dart';
import 'beside.dart';

const kMonitorPresetStorageKey = 'openfader.monitorPresets';
const _maxCount = 128;
const _maxBytes = 1024 * 1024;
const _corrupt = FormatException('Could not read monitor presets.');

typedef MonitorPresetListCheck = bool Function(List<SavedMonitorPreset> items);
StateError get _changed => StateError('Presets changed. Open again.');

/// One ordered queue across all pickers. Reads use the uncached API so a
/// failed platform write never becomes a successful save in the UI.
final class MonitorPresetLibrary {
  const MonitorPresetLibrary();

  static Future<void> _tail = Future.value();

  Future<T> _queue<T>(Future<T> Function() action) {
    final next = _tail.then((_) => action());
    _tail = next.then<void>((_) {}, onError: (_) {});
    return next;
  }

  Future<T> _ordered<T>(Future<T> Function(SharedPreferencesAsync) action) =>
      _queue(() => _preferences(action));

  Future<T> _preferences<T>(
    Future<T> Function(SharedPreferencesAsync) action,
  ) async {
    try {
      return await action(SharedPreferencesAsync());
    } on FormatException {
      throw _corrupt;
    } on StateError {
      rethrow;
    } catch (_) {
      throw StateError('Monitor presets unavailable.');
    }
  }

  /// Reread after any pending changes. Keep rename, deletion and reset
  /// behind the caller's operation, preserving its own error and receipt.
  Future<T> whileSaved<T>(
    SavedMonitorPreset item,
    Future<T> Function() action,
  ) => _queue(() async {
    final all = (await _preferences(_read)).items;
    if (!item.matches(all.where((entry) => entry.id == item.id).singleOrNull)) {
      throw _changed;
    }
    return action();
  });

  Future<List<SavedMonitorPreset>> load() async =>
      List.unmodifiable((await loadStored()).items);

  Future<StoredPresets<SavedMonitorPreset>> loadStored() => _ordered(_read);

  Future<StoredPresets<SavedMonitorPreset>> _read(
    SharedPreferencesAsync prefs,
  ) async {
    final raw = await prefs.getString(kMonitorPresetStorageKey);
    if (raw == null) {
      if (await prefs.containsKey(kMonitorPresetStorageKey)) throw _corrupt;
      return (items: <SavedMonitorPreset>[], unread: const []);
    }
    if (raw.length > _maxBytes || utf8.encode(raw).length > _maxBytes) {
      throw _corrupt;
    }
    final doc = jsonDecode(raw);
    if (doc is! Map ||
        doc.length != 2 ||
        doc['version'] is! int ||
        doc['version'] != 1 ||
        doc['items'] is! List) {
      throw _corrupt;
    }
    final items = doc['items'] as List;
    if (items.length > _maxCount) throw _corrupt;
    return readStored(items, SavedMonitorPreset.fromJson, _unique);
  }

  (String, bool, int) _scope(SavedMonitorPreset item) =>
      (item.preset.layout, item.preset.stereo, item.preset.width);

  bool _unique(List<SavedMonitorPreset> items) {
    final ids = <String>{};
    final names = <((String, bool, int), String)>{};
    return items.every(
      (item) =>
          ids.add(item.id) &&
          names.add((_scope(item), item.name.toLowerCase())),
    );
  }

  Future<void> _change(
    String id,
    SavedMonitorPreset? Function(SavedMonitorPreset?) edit, {
    MonitorPresetListCheck? check,
  }) => _ordered((prefs) async {
    // A malformed or newer document blocks every routine mutation.
    final (:items, :unread) = await _read(prefs);
    if (check != null && !check(items)) throw _changed;
    final index = items.indexWhere((item) => item.id == id);
    final current = index < 0 ? null : items[index];
    final next = edit(current);
    if (next == null) {
      if (index < 0) throw StateError('Preset not found.');
      items.removeAt(index);
    } else if (current != null) {
      if (_scope(current) != _scope(next)) {
        throw StateError('Monitor layout changed.');
      }
      items[index] = next;
    } else {
      items.add(next);
    }
    await _write(prefs, _document(items, unread));
  });

  String _document(List<SavedMonitorPreset> items, List<Object?> unread) {
    if (!_unique(items)) throw StateError('Name already used.');
    final data = jsonEncode({
      'version': 1,
      'items': [for (final item in items) item.toJson(), ...unread],
    });
    if (items.length + unread.length > _maxCount ||
        utf8.encode(data).length > _maxBytes) {
      throw StateError('There is no more room for monitor presets. Delete some first.');
    }
    return data;
  }

  Future<void> _write(SharedPreferencesAsync prefs, String data) async {
    await prefs.setString(kMonitorPresetStorageKey, data);
    if (await prefs.getString(kMonitorPresetStorageKey) != data) {
      throw StateError('The preset was not saved. Try again.');
    }
  }

  /// Adds presets of a file beside the present ones. With [check] nothing is
  /// written.
  Future<void> addAll(List<SavedMonitorPreset> added, {bool check = false}) =>
      _ordered((prefs) async {
        final (:items, :unread) = await _read(prefs);
        final data = _document(
          besideOwn(
            items,
            added,
            toJson: (preset) => preset.toJson(),
            fromJson: SavedMonitorPreset.fromJson,
            scope: _scope,
          ),
          unread,
        );
        if (!check) await _write(prefs, data);
      });

  Future<void> save(
    SavedMonitorPreset item, {
    MonitorPresetListCheck? current,
  }) => _change(item.id, (previous) {
    if (previous != null) throw _changed;
    return item;
  }, check: current);

  // Recheck the exact selected record inside the serialized mutation.
  // An older picker must never rename, delete or export a replacement.
  Future<void> rename(SavedMonitorPreset item, String name) =>
      _change(item.id, (current) {
        if (!item.matches(current)) throw _changed;
        final error = validateMonitorPresetName(name);
        if (error != null) throw StateError(error);
        return SavedMonitorPreset(id: item.id, name: name, preset: item.preset);
      });

  Future<void> delete(SavedMonitorPreset item) => _change(item.id, (current) {
    if (!item.matches(current)) throw _changed;
    return null;
  });

  Future<MonitorPresetFile?> pickFile() async {
    final tooLarge = StateError('Preset file too large.');
    try {
      final file = await openDialog(
        () => FilePicker.pickFile(
          dialogTitle: 'Import monitor preset',
          type: FileType.custom,
          allowedExtensions: const ['json'],
        ),
      );
      if (file == null) return null;
      if ((file.lengthSync() ?? 0) > MonitorPresetFile.maxBytes) throw tooLarge;
      final buffer = BytesBuilder();
      await for (final chunk in file.readAsByteStream()) {
        if (buffer.length + chunk.length > MonitorPresetFile.maxBytes) {
          throw tooLarge;
        }
        buffer.add(chunk);
      }
      return MonitorPresetFile.parse(buffer.takeBytes());
    } on FormatException {
      throw StateError('Choose an OpenFader monitor preset.');
    } on FileDialogException {
      rethrow;
    } catch (error) {
      if (identical(error, tooLarge)) rethrow;
      throw StateError('Could not open preset file.');
    }
  }

  /// Serialize the handoff with the other local picker operations. The
  /// native save dialog owns the destination. No folder access is needed.
  Future<void> exportFile(
    SavedMonitorPreset item,
    MonitorPresetListCheck current,
  ) => _ordered((prefs) async {
    final all = (await _read(prefs)).items;
    if (!current(all) ||
        !item.matches(all.where((entry) => entry.id == item.id).singleOrNull)) {
      throw _changed;
    }
    final stem = item.name.replaceAll(RegExp(r'[^a-zA-Z0-9 _-]+'), '_');
    final bytes = MonitorPresetFile.encode(item);
    try {
      await saveFileAs(
        title: 'Export monitor preset',
        name: 'OpenFader-$stem.monitor.json',
        mimeType: 'application/json',
        bytes: bytes,
      );
    } on FileDialogException {
      rethrow;
    } catch (_) {
      throw StateError('Could not export preset.');
    }
  });

  /// Only a deliberate settings reset may clear an unreadable document.
  Future<void> clear() => _ordered((prefs) async {
    await prefs.remove(kMonitorPresetStorageKey);
    if (await prefs.containsKey(kMonitorPresetStorageKey)) {
      throw StateError('Monitor presets could not be cleared.');
    }
  });
}
