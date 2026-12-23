import 'dart:convert';
import 'dart:math';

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
