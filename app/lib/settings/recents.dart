// Persisted recent mixers (name, model, address, driver), shared by the Connections
// screen and the Settings forget flows. One JSON list.
library;

import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../core/model_names.dart';
import 'last_views.dart';
import 'prefs.dart';

class RecentMixerEntry {
  final String name;
  final String addr;
  final String driver;

  /// What the mixer said of itself when it was last connected.
  final String model, reportedName;
  const RecentMixerEntry(
      {required this.name,
      required this.addr,
      this.driver = 'auto',
      this.model = '',
      this.reportedName = ''});

  /// Its name, or the address where none is known.
  String get title =>
      !_named ? addr : name.trim() == model ? shownModel : name.trim();
  String get shownModel => ModelNames.of(model);
  bool get _named => name.trim().isNotEmpty && name.trim() != addr;

  /// What the title leaves out.
  String get detail => [
        if (model.isNotEmpty && shownModel != title) shownModel,
        if (addr != title) addr,
      ].join(', ');
}

class RecentMixers extends ChangeNotifier {
  RecentMixers._();
  static final RecentMixers instance = RecentMixers._();
  static bool _loadStarted = false;

  static const key = 'openfader.recentMixers';

  List<RecentMixerEntry> _items = [];
  List<RecentMixerEntry> get items => List.unmodifiable(_items);

  static void ensureLoaded() {
    if (_loadStarted) return;
    _loadStarted = true;
    instance.load();
  }

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    _items = _decode(prefs.getString(key));
    notifyListeners();
  }

  static List<RecentMixerEntry> _decode(String? raw) {
    if (raw == null || raw.isEmpty) return [];
    try {
      final list = jsonDecode(raw) as List;
      for (final e in list.whereType<Map<String, dynamic>>()) {
        ModelNames.learn('${e['model'] ?? ''}', e['model_name']);
      }
      return [
        for (final e in list)
          if (e is Map<String, dynamic> && '${e['addr'] ?? ''}'.isNotEmpty)
            RecentMixerEntry(
                name: '${e['name'] ?? ''}',
                addr: '${e['addr'] ?? ''}',
                driver: '${e['driver'] ?? 'auto'}',
                model: '${e['model'] ?? ''}',
                reportedName: '${e['reported_name'] ?? ''}'),
      ];
    } catch (_) {
      return [];
    }
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    final saved = await prefs.setString(
        key,
        jsonEncode([
          for (final r in _items)
            {
              'name': r.name,
              'addr': r.addr,
              'driver': r.driver,
              if (r.model.isNotEmpty) 'model': r.model,
              if (r.shownModel != r.model) 'model_name': r.shownModel,
              if (r.reportedName.isNotEmpty) 'reported_name': r.reportedName,
            }
        ]));
    if (!saved) {
      await prefs.reload();
      _items = _decode(prefs.getString(key));
      notifyListeners();
      throw StateError('Saved mixers could not be updated.');
    }
    notifyListeners();
  }

  // Separate from recents: reconnect-last keeps its type even after an entry
  // is explicitly forgotten from the recent-mixers list.
  static const _lastConnectionKey = 'openfader.lastConnectionType';

  static Future<void> rememberLastConnection(String addr, String driver) async {
    final prefs = await SharedPreferences.getInstance();
    if (!await prefs.setString(
        _lastConnectionKey, jsonEncode({'addr': addr, 'driver': driver}))) {
      throw StateError('The last mixer type could not be saved.');
    }
  }

  /// The saved name of a mixer, or its address.
  static String nameOf(String addr) {
    final host = addr.trim().toLowerCase();
    for (final entry in instance._items) {
      if (entry.addr.trim().toLowerCase() == host) {
        final name = entry.name.trim();
        if (name.isNotEmpty) return entry.title;
      }
    }
    return addr;
  }

  static Future<String> savedDriverFor(String addr) async {
    final prefs = await SharedPreferences.getInstance();
    final host = addr.trim().toLowerCase();
    try {
      final last = jsonDecode(prefs.getString(_lastConnectionKey) ?? '{}');
      if (last is Map && '${last['addr']}'.trim().toLowerCase() == host) {
        return '${last['driver'] ?? 'auto'}';
      }
    } catch (_) {
      // Older installs have no separate last-connection record.
    }
    for (final entry in _decode(prefs.getString(key))) {
      if (entry.addr.trim().toLowerCase() == host) return entry.driver;
    }
    return 'auto';
  }

  /// Record every successful network connection, most recent first.
  Future<void> remember(String name, String addr, {String? driver}) async {
    if (addr.isEmpty) return;
    final i = _items.indexWhere((r) => r.addr == addr);
    final previous = i < 0 ? null : _items[i];
    final entry = RecentMixerEntry(
        // An address is no name and does not replace one.
        name: name.isEmpty || name == addr ? previous?.name ?? '' : name,
        addr: addr,
        driver: driver ?? previous?.driver ?? 'auto',
        model: previous?.model ?? '',
        reportedName: previous?.reportedName ?? '');
    if (previous != null) {
      if (i == 0 &&
          previous.name == entry.name &&
          previous.driver == entry.driver) {
        return;
      }
      _items.removeAt(i);
    }
    _items.insert(0, entry);
    await _save();
  }

  /// Keeps the name and model that a saved mixer reports. A name that the user
  /// gave it stays. Empty values change nothing.
  Future<void> report(String addr, {String name = '', String model = ''}) async {
    final i = _items.indexWhere((r) => r.addr == addr);
    if (i < 0) return;
    final old = _items[i];
    final own = old._named &&
        old.name.trim() != old.reportedName &&
        old.name.trim() != old.model &&
        old.name.trim() != model &&
        old.name.trim() != ModelNames.of(model);
    final entry = RecentMixerEntry(
        name: name.isEmpty || own ? old.name : name,
        addr: addr,
        driver: old.driver,
        model: model.isEmpty ? old.model : model,
        reportedName: name.isEmpty ? old.reportedName : name);
    if (entry.name == old.name &&
        entry.model == old.model &&
        entry.reportedName == old.reportedName) {
      return;
    }
    _items[i] = entry;
    await _save();
  }

  /// The computer or mixer of this row has a new address.
  Future<void> move(String before, String addr) async {
    final i = _items.indexWhere((r) => r.addr == before);
    if (i < 0 || before == addr) return;
    final old = _items[i];
    _items[i] = RecentMixerEntry(
        name: old.name == before ? '' : old.name,
        addr: addr,
        driver: old.driver,
        model: old.model,
        reportedName: old.reportedName);
    final moved = _items[i];
    _items.removeWhere((r) => r.addr == addr && !identical(r, moved));
    await _save();
  }

  Future<void> forget(String addr) async {
    _items.removeWhere((r) => r.addr == addr);
    await LastViews.forget(addr);
    await PrefsService.instance.forgetLast(addr);
    await _save();
  }

  Future<void> clear() async {
    await LastViews.forgetAll();
    await PrefsService.instance.forgetAllLast();
    if (_items.isEmpty) return;
    _items = [];
    await _save();
  }
}
