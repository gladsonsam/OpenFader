import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../mixer/mixer_setup.dart';

/// Saved layouts belong to a mixer, not to its network address.
///
/// Every provider reports a model and most report a console name, so those two
/// identify a mixer. Until now layouts were saved under the address. The first
/// time a mixer is seen under its name, a copy of the best earlier data becomes
/// its own. The earlier entries are never changed or removed.
class MixerScopes {
  final SharedPreferences _prefs;
  MixerScopes(this._prefs);

  static const recordKey = 'openfader.mixerScopes.v1';
  static const groupsKey = 'openfader.monitorGroups';
  static const selectionKey = 'openfader.mixerSelection.v1';
  static const exclusiveSoloKey = 'openfader.exclusiveSolo';

  static const muteLocksKey = 'openfader.muteLocks';

  /// The layout of a mixer that no longer shares the common one.
  static const ownLayoutKey = 'openfader.layout.own';
  static const setupsKey = 'openfader.layout.setups';
  static const backupsKey = 'openfader.layout.backups';

  static const _copied = [
    selectionKey,
    exclusiveSoloKey,
    muteLocksKey,
    ownLayoutKey,
    setupsKey,
    backupsKey,
  ];

  /// Everything an earlier version saved under an address.
  static const _addressed = [
    ..._copied,
    MixerSetup.viewsKey,
    MixerSetup.surfaceKey,
    MixerSetup.savedKey,
  ];

  /// Earlier scopes to read from while a copy could not be saved.
  final _unsaved = <String, List<String>>{};
  int get unsaved => _unsaved.length;

  /// Scopes that can answer for [scope], best first.
  Iterable<String> readable(String scope) => [scope, ...?_unsaved[scope]];

  Object? read(String key, String scope) {
    for (final source in readable(scope)) {
      final value = _prefs.get('$key.$source');
      if (value != null) return value;
    }
    return null;
  }

  /// The scope for this mixer, and the copy of earlier data when it is new.
  (String, Future<bool>?) open({
    required String driver,
    required String model,
    required String name,
    required String address,
  }) {
    final family = '$driver:$model:';
    final record = _record(family);
    final byAddress = record.addresses[address];
    final trimmed = name.trim();
    // A console that did not report its name this time is still the mixer
    // last seen at this address, or the last one of this model.
    final scope = trimmed.isNotEmpty
        ? '$family$_nameMark$trimmed'
        : byAddress ?? record.last ?? '$family$_nameMark';
    if (record.known.contains(scope)) {
      return record.last == scope && byAddress == scope
          ? (scope, null)
          : (scope, _save(family, record.seen(scope, address)));
    }
    final earlier = _earlierScopes(family);
    final here = '$family$address';
    final sources = byAddress != null
        ? [byAddress]
        : record.known.isEmpty
            ? [
                if (earlier.contains(here)) here,
                for (final source in earlier)
                  if (source != here) source,
              ]
            : [earlier.contains(here) ? here : record.last ?? here];
    _unsaved[scope] = sources;
    return (scope, _adopt(driver, model, family, scope, sources, record, address));
  }

  /// The scope of a mixer that is only simulated. It has no name to go by.
  (String, Future<bool>?) openOffline({
    required String driver,
    required String model,
    required String address,
  }) {
    final scope = '$driver:$model:';
    final record = _record(scope);
    if (record.known.contains(scope)) return (scope, null);
    final here = '$scope$address';
    final sources = [
      if (address.isNotEmpty) here,
      for (final source in _earlierScopes(scope))
        if (source != here) source,
    ];
    _unsaved[scope] = sources;
    return (scope, _adopt(driver, model, scope, scope, sources, record, address));
  }

  static const _nameMark = 'name=';

  Future<bool> _adopt(
    String driver,
    String model,
    String family,
    String scope,
    List<String> sources,
    _ScopeRecord record,
    String address,
  ) async {
    try {
      final writes = <Future<bool>>[];
      for (final key in _copied) {
        final target = '$key.$scope';
        if (_prefs.containsKey(target)) continue;
        final value =
            sources.map((s) => _prefs.get('$key.$s')).nonNulls.firstOrNull;
        if (value is bool) writes.add(_prefs.setBool(target, value));
        if (value is String) writes.add(_prefs.setString(target, value));
      }
      for (final entry in _groupCopies(driver, model, family, scope, sources)
          .entries) {
        writes.add(_prefs.setString(entry.key, entry.value));
      }
      final setup = MixerSetup.load(_prefs).adopt(scope, sources);
      writes.add(_prefs.setString(MixerSetup.key, setup.encode()));
      if ((await Future.wait(writes)).contains(false) ||
          !await _save(family, record.seen(scope, address))) {
        throw StateError('Saved layouts could not be copied.');
      }
      _unsaved.remove(scope);
      return true;
    } catch (_) {
      // The cache may hold values the platform refused. Read the originals
      // for the rest of this run and try the copy again next time.
      await _prefs.reload();
      return false;
    }
  }

  /// Earlier layouts for a mixer whose copy could not be saved.
  MixerSetup adoptUnsaved(MixerSetup setup) => _unsaved.entries.fold(
      setup, (setup, entry) => setup.adopt(entry.key, entry.value));

  /// Saved groups name their mixer inside an encoded key.
  Map<String, String> _groupCopies(String driver, String model, String family,
      String scope, List<String> sources) {
    final copies = <String, String>{};
    for (final source in sources) {
      final slot = source.startsWith('$family$_nameMark')
          ? source
          : source.substring(family.length);
      for (final key in _prefs.getKeys()) {
        if (!key.startsWith('$groupsKey.')) continue;
        final parts = groupKeyParts(key.substring(groupsKey.length + 1));
        final at = parts?.indexOf(driver) ?? -1;
        if (parts == null ||
            at < 0 ||
            parts.length < at + 3 ||
            parts[at + 1] != model ||
            parts[at + 2] != slot) {
          continue;
        }
        final target = '$groupsKey.${groupKey([...parts]..[at + 2] = scope)}';
        final value = _prefs.getString(key);
        if (value != null && !_prefs.containsKey(target)) {
          copies.putIfAbsent(target, () => value);
        }
      }
    }
    return copies;
  }

  /// Saved groups for [key], or the ones an unfinished copy still points at.
  String? readGroups(String key) {
    final own = _prefs.getString('$groupsKey.$key');
    final parts = own == null && _unsaved.isNotEmpty ? groupKeyParts(key) : null;
    if (parts == null) return own;
    for (final entry in _unsaved.entries) {
      final at = parts.indexOf(entry.key);
      if (at < 0) continue;
      for (final source in entry.value) {
        final slot = source.contains(_nameMark)
            ? source
            : source.split(':').sublist(2).join(':');
        final value = _prefs
            .getString('$groupsKey.${groupKey([...parts]..[at] = slot)}');
        if (value != null) return value;
      }
    }
    return null;
  }

  static String groupKey(List<Object?> parts) =>
      base64Url.encode(utf8.encode(jsonEncode(parts)));

  static List<Object?>? groupKeyParts(String key) {
    try {
      final parts = jsonDecode(utf8.decode(base64Url.decode(key)));
      return parts is List ? [...parts] : null;
    } catch (_) {
      return null;
    }
  }

  /// Everything saved under an address for this model.
  Set<String> _earlierScopes(String family) => {
        for (final stored in _prefs.getKeys())
          for (final key in _addressed)
            if (stored.startsWith('$key.$family'))
              if (stored.substring(key.length + 1 + family.length)
                  case final rest
                  when rest.isNotEmpty && !rest.startsWith(_nameMark))
                '$family$rest',
      };

  _ScopeRecord _record(String family) =>
      _ScopeRecord.decode(_prefs.getString('$recordKey.$family'));

  Future<bool> _save(String family, _ScopeRecord record) =>
      _prefs.setString('$recordKey.$family', record.encode());
}

class _ScopeRecord {
  final Set<String> known;
  final String? last;
  final Map<String, String> addresses;
  const _ScopeRecord(this.known, this.last, this.addresses);

  _ScopeRecord seen(String scope, String address) => _ScopeRecord(
      {...known, scope}, scope, {...addresses, address: scope});

  String encode() => jsonEncode(
      {'known': [...known], 'last': last, 'addresses': addresses});

  static _ScopeRecord decode(String? raw) {
    try {
      final data = jsonDecode(raw ?? '{}');
      if (data is Map) {
        final last = data['last'];
        return _ScopeRecord(
          {...(data['known'] as List? ?? const []).whereType<String>()},
          last is String ? last : null,
          {...(data['addresses'] as Map? ?? const {}).cast<String, String>()},
        );
      }
    } catch (_) {
      // Without a readable record the mixer is treated as new.
    }
    return const _ScopeRecord({}, null, {});
  }
}
