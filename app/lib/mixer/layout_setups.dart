import 'dart:convert';

import 'layout_file.dart';

/// A whole layout under a name, for one person or one venue.
class LayoutSetup {
  final String id, name;

  /// The layout when it was last in use. Null for one never left so far.
  final LayoutFile? file;
  const LayoutSetup(this.id, this.name, [this.file]);

  static const firstId = 'first';
  static const firstName = 'My setup';

  Map<String, Object?> toJson() => {
    'id': id,
    'name': name,
    'layout': ?_encoded(file),
  };

  static List<LayoutSetup> decodeAll(Object? raw) => [
    for (final row in _rows(raw))
      if ((row['id'], row['name']) case (final String id, final String name))
        LayoutSetup(id, name, _file(row['layout'])),
  ];
}

/// A layout as it was before a change.
class LayoutBackup {
  final DateTime at;

  /// The name of the setup it was in.
  final String setup;
  final LayoutFile file;
  const LayoutBackup(this.at, this.setup, this.file);

  /// All of the last changes, then the last one of each day before.
  static const _recent = 5, _most = 15;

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
