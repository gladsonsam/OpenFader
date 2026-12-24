/// The saved presets that fit, and in a few words how many do not.
typedef PresetList<T> = ({List<T> fit, String? others});

/// Splits [saved]. The words are only about another mixer where all of the
/// others are.
PresetList<T> presetsThatFit<T>(
  Iterable<T> saved, {
  required bool Function(T preset) fits,
  required bool Function(T preset) sameMixer,
}) {
  final fit = <T>[];
  var others = 0, here = 0;
  for (final preset in saved) {
    if (fits(preset)) {
      fit.add(preset);
    } else {
      others++;
      if (sameMixer(preset)) here++;
    }
  }
  return (
    fit: List.unmodifiable(fit),
    others: others == 0
        ? null
        : here == 0
        ? '$others for another mixer'
        : others == 1
        ? '1 does not fit here'
        : '$others do not fit here',
  );
}
