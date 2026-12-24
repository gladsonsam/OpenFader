import 'dart:convert';
import 'dart:typed_data';

import 'layout_match.dart';
import 'mixer_setup.dart';

/// One layout as a file: pages, strips, buttons and colors. It has no address
/// and not the name of a mixer, so it opens on another device or mixer.
class LayoutFile {
  static const format = 'openfader.layout';
  static const version = 1;
  static const maxBytes = 5 * 1024 * 1024;

  final MixerSetup setup;

  /// Null leaves the colors as they are.
  final String? appearance, accent;

  /// What the mixer had that it was made on. Null for an older file and for
  /// the layout of the mixer that has it.
  final LayoutPlace? from;

  const LayoutFile(this.setup, {this.appearance, this.accent, this.from});

  LayoutFile madeOn(LayoutPlace from) =>
      LayoutFile(setup, appearance: appearance, accent: accent, from: from);

  Uint8List encode() => utf8.encode(
    jsonEncode({
      'format': format,
      'version': version,
      'theme': {'appearance': ?appearance, 'accent': ?accent},
      'layout': jsonDecode(setup.encode()),
      'from': ?from?.toJson(),
    }),
  );

  /// Throws a [StateError] that says what is wrong with the file.
  static LayoutFile parse(List<int> bytes) {
    Object? data;
    try {
      data = jsonDecode(utf8.decode(bytes));
    } on FormatException {
      data = null;
    }
    if (data is! Map || data['format'] != format || data['layout'] is! Map) {
      throw StateError('Choose an OpenFader layout file.');
    }
    if (data['version'] is! int || data['version'] as int > version) {
      throw StateError('This layout was made by a newer OpenFader.');
    }
    final setup = MixerSetup.decode(jsonEncode(data['layout']));
    if (setup == null) throw StateError('The layout file could not be read.');
    final theme = data['theme'];
    String? choice(String key) =>
        theme is Map && theme[key] is String ? theme[key] as String : null;
    return LayoutFile(
      setup,
      appearance: choice('appearance'),
      accent: choice('accent'),
      from: LayoutPlace.decode(data['from']),
    );
  }
}
