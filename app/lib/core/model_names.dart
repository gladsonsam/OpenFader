/// What a person calls a mixer model, beside the text that the mixer reports.
/// Files, presets and saved mixers keep the reported text.
abstract final class ModelNames {
  static final _names = <String, String>{};

  static void learn(String model, Object? name) {
    if (name is String && name.isNotEmpty) _names[model] = name;
  }

  /// [model] for a person. One without a known name shows as it is.
  static String of(String model) => _names[model] ?? model;
}
