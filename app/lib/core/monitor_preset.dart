import 'dart:convert';
import 'dart:typed_data';

import 'mix_copy.dart' show MixContribution, MixCopyPreview;

/// A device-local name wraps the engine's portable monitor document.
/// No mixer, master, mute, permission or session state is persisted.
const kMonitorPresetMaxNameLength = 64;
const _maxRows = 256;
const _maxBytes = 124 * 1024;
const _invalid = FormatException('This monitor preset cannot be read.');

bool _text(Object? value) =>
    value is String &&
    value.length <= 128 &&
    value.trim().isNotEmpty &&
    utf8.encode(value).length <= 128 &&
    _validCharacters(value);

bool _validCharacters(String value) => !value.runes.any(
  (c) => c < 32 || (c >= 127 && c < 160) || (c >= 0xd800 && c <= 0xdfff),
);

String? validateMonitorPresetName(String name) {
  if (name.trim().isEmpty) return 'Enter a preset name.';
  if (name.trim().length > kMonitorPresetMaxNameLength) return 'Name too long.';
  if (!_validCharacters(name)) return 'Use a name without hidden or unusual characters.';
  return null;
}

Map _object(Object? value, Set<String> keys) {
  if (value is! Map ||
      value.length != keys.length ||
      !keys.every(value.containsKey)) {
    throw _invalid;
  }
  return value;
}

// A shortest decimal and a widened Rust f32 describe the same detent.
double? _number(Object? value) {
  if (value == null) return null;
  if (value is! num || !value.isFinite) throw _invalid;
  final n = (Float32List(1)..[0] = value.toDouble()).first;
  if (!n.isFinite || (n == 0 && value != 0)) throw _invalid;
  return n;
}

bool _same(List<String> a, List<String> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}

final class MonitorPresetRow {
  final String key, route;
  final List<String> levelMembers;
  final double? db, pan;

  /// The native number of the choice, as its name can change. Older files
  /// hold the name.
  final String? tap;
  final bool? subgroup;

  /// Null where a send has no switch of its own.
  final bool? on;

  const MonitorPresetRow._(
    this.key,
    this.route,
    this.levelMembers,
    this.db,
    this.pan,
    this.tap,
    this.subgroup,
    this.on,
  );

  factory MonitorPresetRow._read(Object? value, int count, bool stereo) {
    final row = _object(value, {
      'key',
      'route',
      'level_members',
      'level_db',
      'pan',
      'tap',
      'subgroup',
      if (value is Map && value['on'] is bool) 'on',
    });
    final members = row['level_members'];
    final pan = _number(row['pan']);
    if (!_text(row['key']) ||
        !_text(row['route']) ||
        members is! List ||
        members.length > count ||
        !members.every(_text) ||
        !members.contains(row['key']) ||
        members.toSet().length != members.length ||
        (pan != null) != stereo ||
        (row['tap'] != null && !_text(row['tap'])) ||
        row['subgroup'] is! bool?) {
      throw _invalid;
    }
    return MonitorPresetRow._(
      row['key'] as String,
      row['route'] as String,
      List<String>.unmodifiable(members),
      _number(row['level_db']),
      pan,
      row['tap'] as String?,
      row['subgroup'] as bool?,
      row['on'] as bool?,
    );
  }

  Map<String, dynamic> toJson() => {
    'key': key,
    'route': route,
    'level_members': levelMembers,
    'level_db': db,
    'pan': pan,
    'tap': tap,
    'subgroup': subgroup,
    'on': ?on,
  };

  bool _sameTap(MixContribution value) =>
      tap == value.tap || tap != null && tap == value.tapValue?.toString();

  bool _matches(MixContribution value) =>
      db == _number(value.db) &&
      pan == _number(value.pan) &&
      _sameTap(value) &&
      on == value.on &&
      subgroup == value.subgroup;
}

final class MonitorPreset {
  int get version => 1;
  final String layout;
  final bool stereo;
  final int width;
  final List<MonitorPresetRow> rows;
  const MonitorPreset._(this.layout, this.stereo, this.width, this.rows);

  factory MonitorPreset.fromJson(Object? value) {
    final doc = _object(value, const {
      'version',
      'layout',
      'stereo',
      'width',
      'rows',
    });
    final raw = doc['rows'], stereo = doc['stereo'], width = doc['width'];
    if (doc['version'] is! int ||
        doc['version'] != 1 ||
        !_text(doc['layout']) ||
        stereo is! bool ||
        width is! int ||
        width < 1 ||
        width > _maxRows ||
        raw is! List ||
        raw.isEmpty ||
        raw.length > _maxRows) {
      throw _invalid;
    }
    final rows = List<MonitorPresetRow>.unmodifiable(
      raw.map((item) => MonitorPresetRow._read(item, raw.length, stereo)),
    );
    final byKey = {for (final row in rows) row.key: row};
    if (byKey.length != rows.length) throw _invalid;
    for (final row in rows) {
      for (final key in row.levelMembers) {
        final peer = byKey[key];
        if (peer == null ||
            peer.db != row.db ||
            peer.on != row.on ||
            !_same(peer.levelMembers, row.levelMembers)) {
          throw _invalid;
        }
      }
    }
    final result = MonitorPreset._(
      doc['layout'] as String,
      stereo,
      width,
      rows,
    );
    if (utf8.encode(jsonEncode(result.toJson())).length > _maxBytes) {
      throw _invalid;
    }
    return result;
  }

  Map<String, dynamic> toJson() => {
    'version': version,
    'layout': layout,
    'stereo': stereo,
    'width': width,
    'rows': [for (final row in rows) row.toJson()],
  };

  bool matchesLayout({
    required String layout,
    required bool stereo,
    required int width,
    required List<String> strips,
    required double minDb,
    required double maxDb,
    required double offDb,
    required (double, double)? panRange,
  }) {
    if (this.layout != layout ||
        this.stereo != stereo ||
        this.width != width ||
        strips.length != rows.length ||
        stereo && panRange == null) {
      return false;
    }
    try {
      final min = _number(minDb)!, max = _number(maxDb)!, off = _number(offDb)!;
      if (min >= max) return false;
      final range = panRange == null
          ? null
          : (_number(panRange.$1)!, _number(panRange.$2)!);
      if (range != null && range.$1 >= range.$2) return false;
      for (var i = 0; i < rows.length; i++) {
        final row = rows[i], db = row.db, pan = row.pan;
        if (row.key != strips[i] ||
            db != null && (db < min || db > max || db == off) ||
            pan != null &&
                (range == null || pan < range.$1 || pan > range.$2)) {
          return false;
        }
      }
    } on FormatException {
      return false;
    }
    return true;
  }

  /// The server checks the active route and native grid. Compare every
  /// visible target against the exact saved document before offering Apply.
  bool matchesPreview(MixCopyPreview preview) {
    if (preview.from.isNotEmpty ||
        preview.to.length != width ||
        preview.rows.length != rows.length ||
        !preview.to.contains(preview.destination) ||
        preview.to.toSet().length != width) {
      return false;
    }
    try {
      for (var i = 0; i < rows.length; i++) {
        final saved = rows[i], live = preview.rows[i];
        if (saved.key != live.key ||
            !_same(saved.levelMembers, live.levelMembers) ||
            live.quantized ||
            live.omissions.isNotEmpty ||
            !saved._matches(live.source) ||
            !saved._matches(live.after) ||
            (live.before.pan != null) != stereo ||
            !preview.menu.live && !saved._sameTap(live.before) ||
            live.before.subgroup != saved.subgroup) {
          return false;
        }
      }
    } on FormatException {
      return false;
    }
    return true;
  }
}

final class SavedMonitorPreset {
  final String id, name;
  final MonitorPreset preset;

  SavedMonitorPreset({
    required this.id,
    required String name,
    required this.preset,
  }) : name = name.trim() {
    if (!_text(id) ||
        id.trim() != id ||
        validateMonitorPresetName(name) != null) {
      throw _invalid;
    }
  }

  factory SavedMonitorPreset.fromJson(Object? value) {
    final item = _object(value, const {'id', 'name', 'preset'});
    if (item['id'] is! String || item['name'] is! String) throw _invalid;
    return SavedMonitorPreset(
      id: item['id'] as String,
      name: item['name'] as String,
      preset: MonitorPreset.fromJson(item['preset']),
    );
  }

  bool matches(SavedMonitorPreset? other) =>
      other != null &&
      id == other.id &&
      name == other.name &&
      jsonEncode(preset.toJson()) == jsonEncode(other.preset.toJson());

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'preset': preset.toJson(),
  };
}

/// One portable mix. The library identity, active mixer, review token and
/// any executable commands are outside this file format.
final class MonitorPresetFile {
  static const maxBytes = _maxBytes + 1024;
  static const _format = 'openfader.monitor-preset';
  final String name;
  final MonitorPreset preset;
  const MonitorPresetFile._(this.name, this.preset);

  factory MonitorPresetFile.parse(Uint8List bytes) {
    if (bytes.isEmpty || bytes.length > maxBytes) throw _invalid;
    // Count fields before the native decoder coalesces repeated keys.
    // Only a one-to-one mapping of document fields is safe to accept.
    var extraFields = 0;
    final decoded = jsonDecode(
      utf8.decode(bytes),
      reviver: (key, value) {
        if (key is String) extraFields++;
        if (value is Map) extraFields -= value.length;
        return value;
      },
    );
    if (extraFields != 0) throw _invalid;
    final doc = _object(decoded, const {
      'format',
      'version',
      'label',
      'preset',
    });
    final name = doc['label'];
    if (doc['format'] != _format ||
        doc['version'] is! int ||
        doc['version'] != 1 ||
        name is! String ||
        name != name.trim() ||
        validateMonitorPresetName(name) != null) {
      throw _invalid;
    }
    return MonitorPresetFile._(name, MonitorPreset.fromJson(doc['preset']));
  }

  static Uint8List encode(SavedMonitorPreset item) {
    final bytes = utf8.encode(
      jsonEncode({
        'format': _format,
        'version': 1,
        'label': item.name,
        'preset': item.preset.toJson(),
      }),
    );
    if (bytes.length > maxBytes) throw _invalid;
    return bytes;
  }
}
