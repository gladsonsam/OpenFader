/// What a page window asks the main window to show.
class PageWindowAsk {
  /// The name of a place in the app. Null only brings the window to the front.
  final String? place;

  /// The strip to open there, by its key, or the output to process.
  final String? strip, output;

  /// The processor to open.
  final String? tab;
  const PageWindowAsk({this.place, this.strip, this.output, this.tab});

  Map<String, Object?> toJson() => {
    'place': ?place,
    'strip': ?strip,
    'output': ?output,
    'tab': ?tab,
  };

  static PageWindowAsk? read(Object? data) {
    if (data is! Map) return null;
    String? text(String key) => switch (data[key]) {
      final String value => value,
      _ => null,
    };
    return PageWindowAsk(
      place: text('place'),
      strip: text('strip'),
      output: text('output'),
      tab: text('tab'),
    );
  }
}
