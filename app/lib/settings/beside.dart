import 'dart:convert';
import 'dart:math';

/// The presets of a library. One that this version cannot read is in [unread]
/// as it was stored. It is written back with the others, so that nothing of it
/// is lost and the others can still be used.
typedef StoredPresets<T> = ({List<T> items, List<Object?> unread});

/// Reads [rows] one by one. Those that do not [fit] together with the ones
/// before them, such as a second one with the same ID, count as unread.
StoredPresets<T> readStored<T>(
  List<Object?> rows,
  T Function(Object?) read,
  bool Function(List<T>) fit,
) {
  final items = <T>[], unread = <Object?>[];
  for (final row in rows) {
    try {
      items.add(read(row));
    } catch (_) {
      unread.add(row);
    }
  }
  if (fit(items)) return (items: items, unread: unread);
  final fitting = <T>[];
  unread.clear();
  for (final row in rows) {
    try {
      final item = read(row);
      if (!fit([...fitting, item])) throw const FormatException();
      fitting.add(item);
    } catch (_) {
      unread.add(row);
    }
  }
  return (items: fitting, unread: unread);
}

/// [name], or with the first number behind it that is not [taken].
String freeName(String name, bool Function(String) taken, {int max = 64}) {
  if (!taken(name)) return name;
  for (var n = 2; ; n++) {
    final end = ' $n';
    final start = name.runes.toList();
    while (String.fromCharCodes(start).length + end.length > max) {
      start.removeLast();
    }
    final next = '${String.fromCharCodes(start).trimRight()}$end';
    if (!taken(next)) return next;
  }
}

/// [own] with the presets of a file beside them. Nothing of [own] changes: a
/// name that is taken gets a number. One that is there already is left out,
/// so opening the same file twice adds nothing.
List<T> besideOwn<T>(
  List<T> own,
  List<T> added, {
  required Map<String, dynamic> Function(T) toJson,
  required T Function(Map<String, dynamic>) fromJson,
  required Object Function(T) scope,
}) {
  final random = Random.secure();
  String name(T item) => (toJson(item)['name'] as String).trim().toLowerCase();
  String content(T item) => jsonEncode(
    toJson(item)
      ..remove('id')
      ..remove('name')
      ..remove('revision')
      ..remove('createdAt')
      ..remove('updatedAt'),
  );
  final all = [...own];
  for (final item in added) {
    final near = [
      for (final other in all)
        if (scope(other) == scope(item)) other,
    ];
    final start = name(item), same = content(item);
    if (near.any((o) => name(o).startsWith(start) && content(o) == same)) {
      continue;
    }
    final names = {for (final other in near) name(other)};
    all.add(
      fromJson({
        ...toJson(item),
        'id': base64Url
            .encode(List.generate(16, (_) => random.nextInt(256)))
            .replaceAll('=', ''),
        'name': freeName(
          (toJson(item)['name'] as String).trim(),
          (name) => names.contains(name.toLowerCase()),
        ),
      }),
    );
  }
  return all;
}
