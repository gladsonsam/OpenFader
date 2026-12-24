import 'dart:math' as math;

/// HTML coordinates before the tablet export's 1.09714756 transform.
/// SafeArea removes only the authored system row (46 phone / 35 tablet).
/// The toolbar owns its geometry; strips map into the remaining height.
class MixerGeometry {
  final bool phone;
  final double height;
  const MixerGeometry({required this.phone, required this.height});
  double get rackH => height / (phone ? 882 : 1259) * (phone ? 62 : 188);
  static const double maxStripWidth = 96;
  static const double largeStripWidth = 108;
  static double stripWidth(double availableWidth, bool phone,
          [int count = 8, double? rail, double most = maxStripWidth]) =>
      phone
          ? math.min(maxStripWidth,
              availableWidth * 104.2 / 466 * 8 / count.clamp(4, 12))
          : math.min(
              most,
              (availableWidth - (rail ?? railWidth(availableWidth))) /
                  (count.clamp(4, 12) + 1));
  /// The mixer's own rail carries Mute groups, Layers and Outputs keys, so it
  /// keeps a wider floor than the shared [railWidth].
  static double mixerRailWidth(double availableWidth) =>
      math.max(112, availableWidth * 93 / 1823);
  static double railWidth(double availableWidth) =>
      math.max(88, availableWidth * 93 / 1823);
}
