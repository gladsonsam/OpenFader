/// How strips are called. The mixer describes its families of strips in the
/// topology, with the word that it numbers them by.
library;

final _range = RegExp(r'\s*(\d+)\s*[-–]\s*\d+$');
final _wordEdge = RegExp(r'([a-z])([A-Z])');
final _gaps = RegExp(r'[\s/]');
final _zeros = RegExp(r'(\D)0+(?=\d)');

/// The number of the first strip of [family]. A label such as "Ch 33-48"
/// tells the numbers in it.
int firstStripNumber(Map family) =>
    int.tryParse(
      _range.firstMatch('${family['label'] ?? ''}'.trim())?.group(1) ?? '',
    ) ??
    1;

/// The strip at [offset] of [family] without a name, such as "Bus 4". Null
/// where the mixer does not say what its strips are.
String? stripPlace(Map family, int offset) {
  if (family['strip_places'] case final List places
      when offset < places.length) {
    return '${places[offset]}';
  }
  final label = '${family['label'] ?? ''}'.trim();
  if (family['count'] == 1 && label.isNotEmpty) return label;
  final prefix = '${family['name_prefix'] ?? ''}'.trim();
  // Several mixers number their buses as mixes.
  final word = family['kind'] == 'bus' && (prefix.isEmpty || prefix == 'Mix')
      ? 'Bus'
      : prefix.isEmpty
      ? label.replaceFirst(_range, '')
      : prefix.replaceAllMapped(
          _wordEdge,
          (m) => '${m[1]} ${m[2]}',
        );
  return word.isEmpty ? null : '$word ${offset + firstStripNumber(family)}';
}

String _plain(String text) => text
    .toLowerCase()
    .replaceAll(_gaps, '')
    .replaceAllMapped(_zeros, (m) => m[1]!);

/// Whether both say the same, as "BUS04" and "Bus 4" do.
bool sameStripName(String a, String b) => _plain(a) == _plain(b);

/// Whether [name] only says which strip it is: the one at [offset] of
/// [family], with this [key]. Nobody gave it that name.
bool isFactoryStripName(String name, String key, Map family, int offset) {
  if (name.trim().isEmpty) return true;
  final number = offset + firstStripNumber(family);
  return [
    stripPlace(family, offset) ?? '',
    if (family['name_prefix'] case final String prefix) '$prefix$number',
    if (key.contains('/')) key,
  ].any((own) => sameStripName(own, name));
}
