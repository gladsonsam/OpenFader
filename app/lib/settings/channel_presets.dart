import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../core/channel_preset.dart';
import 'beside.dart';

const kChannelPresetStorageKey = 'openfader.channelPresets';
const _maxCount = 128;
const _maxBytes = 1024 * 1024;
const _corrupt = FormatException('Could not read channel presets.');

/// All local readers and writers share the same ordered, uncached library.
/// A stale picker cannot replace a newer record or repair a corrupt document.
final class ChannelPresetLibrary {
  const ChannelPresetLibrary();
  static Future<void> _tail = Future.value();
  static int _revision = 0;
  int get revision => _revision;

  Future<T> _ordered<T>(Future<T> Function(SharedPreferencesAsync) action) {
    final next = _tail.then((_) async {
      try {
        return await action(SharedPreferencesAsync());
      } on FormatException {
        throw _corrupt;
      } on StateError {
        rethrow;
      } catch (_) {
        throw StateError('Channel presets unavailable.');
      }
    });
    _tail = next.then<void>((_) {}, onError: (_) {});
    return next;
  }

  bool _unique(List<SavedChannelPreset> items) {
    final ids = <String>{};
    final names = <(String, String, String, String)>{};
    return items.every(
      (item) =>
          ids.add(item.id) &&
          names.add((
            item.driver,
            item.family,
            item.domain,
            item.name.toLowerCase(),
          )),
    );
  }

  Future<List<SavedChannelPreset>> load() async =>
      List.unmodifiable((await loadStored()).items);

  Future<StoredPresets<SavedChannelPreset>> loadStored() => _ordered(_read);

  Future<StoredPresets<SavedChannelPreset>> _read(
    SharedPreferencesAsync prefs,
  ) async {
    final raw = await prefs.getString(kChannelPresetStorageKey);
    if (raw == null) {
      if (await prefs.containsKey(kChannelPresetStorageKey)) throw _corrupt;
      return (items: <SavedChannelPreset>[], unread: const []);
    }
    if (raw.length > _maxBytes || utf8.encode(raw).length > _maxBytes) {
      throw _corrupt;
    }
    final doc = jsonDecode(raw);
    if (doc is! Map ||
        doc.length != 2 ||
        doc['version'] is! int ||
        doc['version'] != 1 ||
        doc['items'] is! List ||
        (doc['items'] as List).length > _maxCount) {
      throw _corrupt;
    }
    return readStored(
      doc['items'] as List,
      SavedChannelPreset.fromJson,
      _unique,
    );
  }

  Future<void> _change(
    SavedChannelPreset? before,
    SavedChannelPreset? after,
    void Function() check,
  ) => _ordered((prefs) async {
    final (:items, :unread) = await _read(prefs);
    if (before == null) {
      items.add(after!);
    } else {
      final index = items.indexWhere(before.sameRecord);
      if (index < 0) throw StateError('Preset changed. Reopen it.');
      if (after == null) {
        items.removeAt(index);
      } else {
        items[index] = after;
      }
    }
    final data = _document(items, unread);
    check();
    await _write(prefs, data);
    check();
  });

  String _document(List<SavedChannelPreset> items, List<Object?> unread) {
    if (!_unique(items)) throw StateError('Name already used.');
    final data = jsonEncode({
      'version': 1,
      'items': [for (final item in items) item.toJson(), ...unread],
    });
    if (items.length + unread.length > _maxCount ||
        utf8.encode(data).length > _maxBytes) {
      throw StateError('There is no more room for channel presets. Delete some first.');
    }
    return data;
  }

  Future<void> _write(SharedPreferencesAsync prefs, String data) async {
    _revision++;
    await prefs.setString(kChannelPresetStorageKey, data);
    if (await prefs.getString(kChannelPresetStorageKey) != data) {
      throw StateError('The preset was not saved. Try again.');
    }
  }

  /// Adds presets of a file beside the present ones. With [check] nothing is
  /// written.
  Future<void> addAll(List<SavedChannelPreset> added, {bool check = false}) =>
      _ordered((prefs) async {
        final (:items, :unread) = await _read(prefs);
        final data = _document(
          besideOwn(
            items,
            added,
            toJson: (preset) => {...preset.toJson()},
            fromJson: SavedChannelPreset.fromJson,
            scope: (preset) => (preset.driver, preset.family, preset.domain),
          ),
          unread,
        );
        if (!check) await _write(prefs, data);
      });

  Future<void> save(SavedChannelPreset item, void Function() check) =>
      _change(null, item, check);

  Future<void> rename(
    SavedChannelPreset item,
    String name,
    void Function() check,
  ) {
    final error = validateChannelPresetName(name);
    if (error != null) throw StateError(error);
    return _change(item, item.renamed(name), check);
  }

  Future<void> delete(SavedChannelPreset item, void Function() check) =>
      _change(item, null, check);

  Future<void> clear() => _ordered((prefs) async {
    _revision++;
    await prefs.remove(kChannelPresetStorageKey);
    if (await prefs.containsKey(kChannelPresetStorageKey)) {
      throw StateError('Could not clear channel presets.');
    }
  });
}
