import 'package:flutter/foundation.dart';
import 'channel_icon.dart';
export 'channel_icon.dart';

/// Captured identity; selection changes must never retarget an open editor.
class ChannelNameTarget {
  final int session, channel;
  final int? accessEpoch;
  final String key;

  /// Provider-qualified strip identity, independent of its editable name.
  final String? label;
  /// Short strip identifier for use next to an editable name.
  final String? compactLabel;

  /// Actual parameter value; null means it was not available at capture.
  final String? name;

  /// The name only says which strip it is.
  final bool factoryName;
  final String? iconScope;

  /// Empty where nobody gave it one.
  String get givenName => factoryName ? '' : name?.trim() ?? '';
  const ChannelNameTarget(this.session, this.channel, this.key, this.name,
      {this.accessEpoch, this.label, this.compactLabel, this.iconScope,
      this.factoryName = false});
}

/// A strip in a list of names, with its number in its family. Without a name
/// of its own, [name] says which strip it is, such as "Bus 4".
typedef NamedStrip = ({int channel, String number, String name, bool named});
typedef NamedStrips = ({String title, List<NamedStrip> strips});

class ChannelColorChoice {
  final double value;
  final String label;
  final int? rgb;
  final bool inverted;
  const ChannelColorChoice(this.value, this.label, this.rgb,
      {this.inverted = false});
}

class ChannelIconChoice {
  final double value;
  final String label, symbol;
  const ChannelIconChoice(this.value, this.label, this.symbol);
}

/// Rows under [key], directly or from the first presentation that has them.
Object? _presentationRows(Map<String, dynamic>? metadata, String key) {
  final presentations = metadata?['presentations'];

  return metadata?[key] ??
      (presentations is List
          ? presentations
              .whereType<Map>()
              .map((p) => p[key])
              .whereType<List>()
              .firstOrNull
          : null);
}

List<ChannelIconChoice> channelIconChoices(Map<String, dynamic>? metadata) {
  final rows = _presentationRows(metadata, 'symbols');
  if (rows is! List) return const [];
  return [
    for (final row in rows)
      if (row is Map &&
          row['value'] is num &&
          (row['value'] as num).isFinite &&
          row['label'] is String &&
          row['symbol'] is String &&
          (row['symbol'] as String).isNotEmpty)
        ChannelIconChoice((row['value'] as num).toDouble(),
            row['label'] as String, row['symbol'] as String),
  ];
}

List<ChannelColorChoice> channelColorChoices(Map<String, dynamic>? metadata) {
  final rows = _presentationRows(metadata, 'swatches');
  if (rows is! List) return const [];

  return [
    for (final row in rows)
      if (row is Map &&
          row['value'] is num &&
          (row['value'] as num).isFinite &&
          row['label'] is String &&
          (row['rgb'] == null ||
              (row['rgb'] is int &&
                  (row['rgb'] as int) >= 0 &&
                  (row['rgb'] as int) <= 0xffffff)))
        ChannelColorChoice((row['value'] as num).toDouble(),
            row['label'] as String, row['rgb'] as int?,
            inverted: row['inverted'] == true),
  ];
}

/// A supported membership action; IDs are supplied by the store, not the UI.
class ChannelAssignmentChoice {
  final String id, label;

  /// The heading of its kind, and what it is called under that.
  final String kind, short;

  /// Whether it is another main output.
  final bool otherMain;
  const ChannelAssignmentChoice(
    this.id,
    this.label, {
    required this.kind,
    required this.short,
    this.otherMain = false,
  });
}

/// A matching state observation is not a correlated command receipt.
class ChannelAssignmentResult {
  final String? error;

  /// The mixer itself said so, not only the engine that sent it.
  final bool verified;
  const ChannelAssignmentResult(this.error, {this.verified = false});
}

typedef ChannelLinkChange = ({
  String key,
  String field,
  String label,
  String before,
  String after,
});

/// Ordered by the provider. A review is for one pair in one session.
class ChannelLinkReview {
  final bool linked;
  final List<ChannelNameTarget> members;
  final List<ChannelLinkChange> changes;
  ChannelLinkReview(this.linked, List<ChannelNameTarget> pair,
      List<ChannelLinkChange> differences)
      : members = List.unmodifiable(pair),
        changes = List.unmodifiable(differences);
}

abstract class ChannelNameStore implements Listenable {
  List<ChannelAssignmentChoice> assignmentsForChannel(ChannelNameTarget target,
      {bool includeUnknown = false});
  bool? assignmentForChannel(ChannelNameTarget target, String id);
  String? assignmentEditError(ChannelNameTarget target, String id);

  /// Membership events lack request IDs; success means matching state observed.
  Future<ChannelAssignmentResult> assignChannel(
      ChannelNameTarget target, String id, bool value,
      {required bool expected});
  ChannelNameTarget? captureNameTarget([int? channel]);

  ({Object context, bool paired})? channelEditContext(
      ChannelNameTarget target, String field);
  String? nameEditError(ChannelNameTarget target);
  int? get nameByteLimit;

  /// Whether the mixer has [field] on this strip and this device may change it:
  /// name, color, icon, link or mute. Also true while that is not known yet, and
  /// under a lock of another device.
  bool canChange(ChannelNameTarget target, String field);

  /// Null after a matching accepted/verified receipt. Readback authority stays separate.
  Future<String?> renameChannel(ChannelNameTarget target, String name);
  bool nameCanBeEmpty(ChannelNameTarget target);
  List<ChannelColorChoice> colorsForChannel(ChannelNameTarget target);
  double? colorForChannel(ChannelNameTarget target);
  String? colorEditError(ChannelNameTarget target);

  /// Null after the backend accepts the write; this does not claim readback.
  Future<String?> colorChannel(ChannelNameTarget target, double value);

  /// Whether the mixer shows the name and color of the source on this strip.
  /// Null where it cannot, or as long as this is not known. An own name or
  /// color ends it.
  bool? followsSourceName(ChannelNameTarget target);
  bool canFollowSourceName(ChannelNameTarget target);
  void followSourceName(ChannelNameTarget target, bool follow);
  ChannelIconSelection iconForChannel(ChannelNameTarget target);
  ResolvedChannelIcon resolveChannelIcon(ChannelNameTarget target,
      [ChannelIconSelection? selection]);
  List<ChannelIconSelection> get importedChannelIcons;
  String? iconEditError(ChannelNameTarget target);
  String? nativeIconEditError(
      ChannelNameTarget target, ChannelIconSelection value);
  Future<ChannelIconEditResult> iconChannel(
      ChannelNameTarget target, ChannelIconSelection value,
      {bool syncNative = false});
  Future<ChannelIconSelection> importChannelIcon(
      ChannelNameTarget target, Uint8List bytes);
  Future<void> removeUnusedChannelIcon(
      ChannelNameTarget target, ChannelIconSelection selection);
  int? linkPartnerForChannel(ChannelNameTarget target);
  bool? linkedForChannel(ChannelNameTarget target);
  String? linkEditError(ChannelNameTarget target);
  bool get reviewsInputLinks;
  Future<ChannelLinkReview> previewLink(ChannelNameTarget target, bool linked);
  bool linkReviewCurrent(ChannelLinkReview review);
  void discardLinkReview(ChannelLinkReview review);
  Future<String?> applyLink(ChannelLinkReview review);
  Future<String?> linkChannel(ChannelNameTarget target, bool linked);
}
