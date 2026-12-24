import 'dart:convert';

import 'layout_file.dart';
import 'mixer_setup.dart';

/// A whole layout under a name, for one person or one venue.
class LayoutSetup {
  final String id, name;

  /// The layout when it was last in use. Null for one never left so far.
  final LayoutFile? file;

  /// A stored layout that this version cannot read. It is written back as it
  /// was.
  final Object? _unread;
  const LayoutSetup(this.id, this.name, [this.file]) : _unread = null;
  const LayoutSetup._(this.id, this.name, this.file, this._unread);

  LayoutSetup renamed(String name) => LayoutSetup._(id, name, file, _unread);

  static const firstId = 'first';
  static const firstName = 'My layout';

  Map<String, Object?> toJson() => {
    'id': id,
    'name': name,
    'layout': ?(_encoded(file) ?? _unread),
  };

  static LayoutSetup _read(String id, String name, Object? layout) {
    final file = _file(layout);
    return LayoutSetup._(id, name, file, file == null ? layout : null);
  }

  static List<LayoutSetup> decodeAll(Object? raw) => [
    for (final row in _rows(raw))
      if ((row['id'], row['name']) case (final String id, final String name))
        _read(id, name, row['layout']),
  ];
}

/// A whole layout of one mixer. Like a layout file it names no mixer.
class OwnLayout {
  /// The id of the setup it is.
  final String setup;

  /// Colors are only here when opening it changed those of the app.
  final LayoutFile file;

  /// The saved setups, when they were deleted together with it.
  final String? setups;
  const OwnLayout(this.setup, this.file, {this.setups});

  Map<String, Object?> toJson() => {
    'setup': setup,
    'layout': _encoded(file),
    'setups': ?setups,
  };

  static OwnLayout? _read(Object? row) {
    if (row is! Map) return null;
    final file = _file(row['layout']);
    if (file == null) return null;
    final id = row['setup'], setups = row['setups'];
    return OwnLayout(
      id is String ? id : LayoutSetup.firstId,
      file,
      setups: setups is String ? setups : null,
    );
  }
}

/// What a mixer has for itself, saved as one so the two never part.
class OwnLayouts {
  /// Null while the mixer shows the layout all mixers share.
  final OwnLayout? now;

  /// To go back to.
  final OwnLayout? before;

  /// [now] for the mixer it was read for.
  final MixerSetup? layout;
  const OwnLayouts(this.now, this.before, [this.layout]);

  String encode() => jsonEncode({'now': now, 'before': before});

  /// [sizes] is what [MixerSetup.encodeSizes] kept.
  static OwnLayouts decode(String? raw, String scope, String? sizes) {
    Object? data;
    try {
      data = jsonDecode(raw ?? 'null');
    } on FormatException {
      data = null;
    }
    if (data is! Map) return const OwnLayouts(null, null);
    final read = OwnLayout._read(data['now']);
    final now = read == null
        ? null
        : OwnLayout(
            read.setup,
            LayoutFile(
              read.file.setup.withSizes(sizes),
              appearance: read.file.appearance,
              accent: read.file.accent,
            ),
            setups: read.setups,
          );
    return OwnLayouts(
      now,
      OwnLayout._read(data['before']),
      now == null
          ? null
          : const MixerSetup().withShared(now.file.setup, scope),
    );
  }
}

/// A layout as it was before a change.
class LayoutBackup {
  final DateTime at;

  /// The name of the setup it was in.
  final String setup;
  final LayoutFile file;
  const LayoutBackup(this.at, this.setup, this.file);

  /// All of the last changes, then the last one of each day before.
  static const _recent = 10, _most = 20;

  Map<String, Object?> toJson() => {
    'at': at.toUtc().toIso8601String(),
    'setup': setup,
    'layout': _encoded(file),
  };

  static List<LayoutBackup> decodeAll(Object? raw) => [
    for (final row in _rows(raw))
      if ((
            DateTime.tryParse('${row['at']}'),
            row['setup'],
            _file(row['layout']),
          )
          case (final DateTime at, final String setup, final LayoutFile file))
        LayoutBackup(at.toLocal(), setup, file),
  ];

  /// [all] with [next] in front, without the ones that are too many.
  static List<LayoutBackup> add(List<LayoutBackup> all, LayoutBackup next) {
    if (all.firstOrNull case final last?
        when last.setup == next.setup &&
            jsonEncode(_encoded(last.file)) ==
                jsonEncode(_encoded(next.file))) {
      return all;
    }
    final kept = <LayoutBackup>[];
    for (final backup in [next, ...all]) {
      final day = (backup.at.year, backup.at.month, backup.at.day);
      final other = kept.lastOrNull?.at;
      if (kept.length < _recent ||
          day != (other?.year, other?.month, other?.day)) {
        kept.add(backup);
      }
      if (kept.length == _most) break;
    }
    return kept;
  }
}

Object? _encoded(LayoutFile? file) =>
    file == null ? null : jsonDecode(utf8.decode(file.encode()));

LayoutFile? _file(Object? data) {
  if (data == null) return null;
  try {
    return LayoutFile.parse(utf8.encode(jsonEncode(data)));
  } on StateError {
    return null;
  }
}

Iterable<Map> _rows(Object? raw) {
  try {
    final data = raw is String ? jsonDecode(raw) : null;
    return data is List ? data.whereType<Map>() : const [];
  } on FormatException {
    return const [];
  }
}
