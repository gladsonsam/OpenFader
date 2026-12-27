import 'dart:math' as math;

import 'package:flutter/rendering.dart';

import '../../screens/channel.dart' show ChannelTab;
import '../../state/app_store.dart' show StripSend;
import '../../ui/console.dart';
import '../design.dart' show MixerStripMetrics;
import '../geometry.dart';
import '../strip_layout.dart';
import 'processing.dart';

/// How much a strip gives to its icon and name.
enum StripNameSize {
  small,
  roomy,
  large,
  tall;

  bool operator >(StripNameSize other) => index > other.index;
  bool operator <(StripNameSize other) => index < other.index;
}

/// The rows of one type of strip in a box, and how high each of them is. It
/// depends on the layout, the window and the mixer only, never on the open mix
/// or page, so nothing moves when another one opens.
class StripPlan {
  final StripLayout layout;
  final List<StripElement> visible;
  final Map<StripElement, double> heights;
  final Set<StripPreview> previews;
  final List<StripSend> sends;
  final Set<StripElement> noRoom;
  final bool paired;
  final bool muteOnly;
  final bool roomy;
  final double minimumFaderHeight;
  final double identityHeight;
  final double nameHeight;
  final double nameFontSize;
  final double panHeight;
  final double panOverhang;
  final double panReach;
  final ChannelTab? meterLane;
  final Map<StripElement, double> faces;
  final Map<StripElement, ({double least, double automatic, double most})>
  limits;
  final StripNameSize nameSize;

  /// The space in front of each row in [visible].
  final List<double> gaps;

  /// What the rows over and under the fader take, with their spaces.
  final double above, below;

  /// The least that all of it needs.
  final double least;
  const StripPlan._({
    required this.layout,
    required this.visible,
    required this.heights,
    required this.previews,
    required this.sends,
    required this.noRoom,
    required this.paired,
    required this.muteOnly,
    required this.roomy,
    required this.minimumFaderHeight,
    required this.identityHeight,
    required this.nameHeight,
    required this.nameFontSize,
    required this.panHeight,
    required this.panOverhang,
    required this.panReach,
    required this.meterLane,
    required this.faces,
    required this.limits,
    required this.nameSize,
    required this.gaps,
    required this.above,
    required this.below,
    required this.least,
  });

  /// The colour of the channel over the first row.
  static const barHeight = AppDesign.spaceSm;

  static double half(double width, {required bool joined}) =>
      width / 2 + (joined ? AppDesign.spaceXs : AppDesign.spaceXs / 2);

  /// The plan of each type, for a mixer with them side by side. The name has
  /// the size that fits all of them.
  static List<StripPlan> all(
    Iterable<StripLayout> layouts, {
    required StripPlan Function(StripLayout, StripNameSize most) plan,
  }) {
    final plans = [
      for (final layout in layouts) plan(layout, StripNameSize.tall),
    ];
    final size = plans
        .map((plan) => plan.nameSize)
        .reduce((a, b) => a < b ? a : b);
    return [
      for (final (index, layout) in layouts.indexed)
        plans[index].nameSize == size ? plans[index] : plan(layout, size),
    ];
  }

  /// [chosen] without the rows in [absent] and the parts of the processing in
  /// [absentPreviews], which this mixer has nowhere.
  factory StripPlan(
    StripLayout chosen,
    BoxConstraints box, {
    required Set<StripElement> absent,
    required Set<StripPreview> absentPreviews,
    required List<StripSend> Function(StripLayout) sendsOf,
    required bool compact,
    required bool alone,
    required bool editing,
    StripNameSize most = StripNameSize.tall,
  }) {
    final g = MixerGeometry(phone: compact, height: box.maxHeight);
    // On a phone on its side the height goes to the fader: no icon, and one
    // row for Mute, with Solo in it only where that was chosen.
    final short = box.maxHeight < AppDesign.shortHeight;
    final layout = short
        ? chosen
              .copyWith(showArtwork: false)
              .withVisibility(
                StripElement.solo,
                (chosen.soloSideways || alone) &&
                    chosen.shows(StripElement.solo),
              )
        : chosen;
    final shortSurface = box.maxHeight < 800;
    final gap = shortSurface ? AppDesign.spaceXs : AppDesign.spaceSm;
    final previews = layout.previews.difference(absentPreviews);
    var sends = sendsOf(layout);
    // A tall window gives its height to the name and the fader, not to the EQ.
    final fullRackHeight =
        (math.min(g.rackH, AppDesign.touchTarget * 3) *
                (3 / layout.faderWeight).clamp(.6, 1.5))
        .clamp(
          MixerProcessingRack.fullMinHeight +
              (layout.showGainValue ? AppDesign.spaceMd : 0),
          AppDesign.controlHeight * 5,
        );
    final heights = <StripElement, double>{
      StripElement.processing: previews.length == StripLayout.fullPreview.length
          ? fullRackHeight
          : MixerProcessingRack.minimumHeight(previews),
      StripElement.source: AppDesign.touchTarget,
      StripElement.automix: AppDesign.touchTarget,
      StripElement.sends: AppDesign.touchTarget * sends.length,
      StripElement.groups: AppDesign.touchTarget,
      StripElement.buttons: AppDesign.touchTarget,
      StripElement.pan: AppDesign.touchTarget,
      StripElement.mute: AppDesign.touchTarget,
      StripElement.solo: AppDesign.touchTarget,
      StripElement.nameplate: AppDesign.space2xl + AppDesign.spaceXl,
    };
    final visible = [
      for (final row in layout.visibleOrder)
        if (!absent.contains(row)) row,
    ];
    if (sends.isEmpty) visible.remove(StripElement.sends);
    if (previews.isEmpty) visible.remove(StripElement.processing);
    // The cap needs room at both ends of the rail. Keep a usable well
    // while still allowing the compact dynamics rack at short heights.
    // Rows someone added may take more of the travel than the usual ones.
    final added = visible.any((row) => row.optional);
    final paired =
        short &&
        !alone &&
        visible.contains(StripElement.mute) &&
        visible.contains(StripElement.solo);
    if (paired) heights[StripElement.solo] = 0;
    // Halves of a narrow strip are too small to hit the right one. Mute
    // takes the row, and Solo is in the channel.
    // Follows [visible], which loses rows below where the height is short.
    bool joins(StripElement row) => joinedStripRows(visible).contains(row);
    double keyHeight(StripElement row, double height) =>
        joins(row) ? AppDesign.sectionKeyHeight : height;
    heights[StripElement.mute] = keyHeight(
      StripElement.mute,
      AppDesign.touchTarget,
    );
    if (!paired) {
      heights[StripElement.solo] = keyHeight(
        StripElement.solo,
        AppDesign.touchTarget,
      );
    }
    double half() =>
        box.maxWidth / 2 +
        (joins(StripElement.mute) ? AppDesign.spaceXs : AppDesign.spaceXs / 2);
    final muteOnly =
        paired && half() - 2 * AppDesign.spaceXs < AppDesign.space2xl;
    var minimumFaderHeight = math.max(
      200.0,
      added
          ? box.maxHeight * .3
          : short
          ? box.maxHeight * .5 + AppDesign.touchTarget + AppDesign.spaceLg
          : box.maxHeight * .45,
    );
    double fixedHeight() =>
        visible.fold<double>(0, (sum, el) => sum + (heights[el] ?? 0));
    // Pan and the keys already have clear space inside their touch
    // rows. Only add a gap between rows whose paint fills the box.
    bool hasPaintInset(StripElement element) =>
        !joins(element) &&
        (element == StripElement.pan ||
            element == StripElement.mute ||
            element == StripElement.solo);
    double gapBefore(int index) {
      if (hasPaintInset(visible[index])) return 0;
      if (index > 0 && joins(visible[index]) && joins(visible[index - 1])) {
        return 0;
      }
      if (index == 0) return AppDesign.spaceXs;
      return hasPaintInset(visible[index - 1]) ? 0 : gap;
    }

    double rowSpacing() {
      final last = visible.last;
      final bottom =
          barHeight +
          (last == StripElement.nameplate || hasPaintInset(last)
              ? 0.0
              : AppDesign.spaceSm);
      return visible.indexed.fold<double>(
        bottom,
        (sum, row) => sum + gapBefore(row.$1),
      );
    }

    bool faderNeedsSpace([double reserved = 0]) =>
        box.maxHeight - fixedHeight() - rowSpacing() - reserved <
        minimumFaderHeight;
    if (visible.contains(StripElement.processing)) {
      // Remove only previews the operator actually enabled. Never
      // substitute an unrequested EQ when a dynamics-only strip shrinks.
      for (final part in [
        StripPreview.gain,
        StripPreview.gate,
        StripPreview.comp,
      ]) {
        if (!faderNeedsSpace() || previews.length == 1) break;
        if (previews.remove(part)) {
          heights[StripElement.processing] = MixerProcessingRack.minimumHeight(
            previews,
          );
        }
      }
      if (faderNeedsSpace()) visible.remove(StripElement.processing);
    }
    for (final row in [
      StripElement.groups,
      StripElement.source,
      StripElement.automix,
      StripElement.buttons,
    ]) {
      if (faderNeedsSpace()) visible.remove(row);
    }
    while (visible.contains(StripElement.sends) && faderNeedsSpace()) {
      sends = sends.sublist(0, sends.length - 1);
      heights[StripElement.sends] = AppDesign.touchTarget * sends.length;
      if (sends.isEmpty) visible.remove(StripElement.sends);
    }
    // Pan is secondary to level control on the shortest surfaces; it is
    // still accessible by opening the channel. Mute and Solo stay at hand.
    if (faderNeedsSpace()) {
      visible.remove(StripElement.pan);
    }
    final noRoom = {
      for (final row in layout.visibleOrder)
        if (!absent.contains(row) &&
            (!visible.contains(row) || muteOnly && row == StripElement.solo))
          row,
    };
    if (paired) {
      visible.remove(StripElement.solo);
      heights.remove(StripElement.solo);
    }
    // On a landscape phone, keep the name and the cap in the same
    // viewport after previews and pan have yielded their space.
    if (faderNeedsSpace()) {
      minimumFaderHeight = math.max(
        AppDesign.touchTarget * 2,
        box.maxHeight - fixedHeight() - rowSpacing(),
      );
    }
    const roomyNameReserve = AppDesign.space2xl + AppDesign.spaceSm;
    const roomyNameHeight = MixerStripMetrics.nameBandHeight;
    const roomyIdentityHeight = AppDesign.touchTarget;
    const largerIdentityHeight = AppDesign.controlHeight + AppDesign.spaceXs;
    const largerNameReserve = AppDesign.controlHeight;
    const largerNameHeight = MixerStripMetrics.nameBandHeight;
    const extraToggleHeight = AppDesign.controlHeight - AppDesign.touchTarget;
    final extraHeight =
        roomyIdentityHeight -
        AppDesign.space2xl +
        roomyNameReserve -
        AppDesign.spaceXl +
        [
              StripElement.mute,
              StripElement.solo,
            ].where((row) => visible.contains(row) && !joins(row)).length *
            extraToggleHeight;
    final roomy =
        // A width may not move the rows of a short strip.
        (short || box.maxWidth >= AppDesign.touchTarget * 2) &&
        most > StripNameSize.small &&
        !faderNeedsSpace(extraHeight);
    final largerIdentity =
        roomy &&
        most > StripNameSize.roomy &&
        !faderNeedsSpace(
          extraHeight +
              largerIdentityHeight -
              roomyIdentityHeight +
              largerNameReserve -
              roomyNameReserve,
        );
    const tallIdentityHeight = largerIdentityHeight + AppDesign.spaceXl;
    const tallNameHeight = AppDesign.controlHeight - AppDesign.spaceSm;
    final tallIdentity =
        largerIdentity &&
        most > StripNameSize.large &&
        box.maxHeight >= AppDesign.tallHeight &&
        !faderNeedsSpace(
          extraHeight +
              tallIdentityHeight -
              roomyIdentityHeight +
              tallNameHeight -
              largerNameHeight +
              largerNameReserve -
              roomyNameReserve,
        );
    final (baseIdentityHeight, tapeHeight, nameFontSize) = tallIdentity
        ? (tallIdentityHeight, tallNameHeight, AppDesign.sectionTitle)
        : largerIdentity
        ? (largerIdentityHeight, largerNameHeight, AppDesign.controlLabel)
        : roomy
        ? (roomyIdentityHeight, roomyNameHeight, AppDesign.controlLabel)
        : (AppDesign.space2xl, AppDesign.spaceXl, AppDesign.body);
    var identityHeight = baseIdentityHeight;
    var nameHeight = tapeHeight;
    if (roomy) {
      heights[StripElement.nameplate] = identityHeight + nameHeight;
      for (final row in const [StripElement.mute, StripElement.solo]) {
        heights[row] = keyHeight(row, AppDesign.controlHeight);
      }
    }
    final toggleHeight = roomy
        ? AppDesign.actionLargeHeight
        : AppDesign.touchTarget - AppDesign.spaceSm;
    final panIndex = visible.indexOf(StripElement.pan);
    final meterLane = previews.contains(StripPreview.comp)
        ? ChannelTab.comp
        : previews.contains(StripPreview.gate)
        ? ChannelTab.gate
        : null;
    // Extend Pan's drag area into the meter lane above it. A tap in
    // that lane still opens processing. EQ and the toggles stay separate.
    final sharesMeterLane =
        panIndex > 0 &&
        visible[panIndex - 1] == StripElement.processing &&
        meterLane != null;
    const extraPanHeight = AppDesign.space2xl - AppDesign.spaceXl;
    final tallerPan =
        roomy &&
        panIndex >= 0 &&
        !faderNeedsSpace(sharesMeterLane ? extraPanHeight : 0);
    var panHeight = tallerPan ? AppDesign.space2xl : AppDesign.spaceXl;
    final panOverhang = sharesMeterLane
        ? AppDesign.touchTarget - AppDesign.spaceXl - AppDesign.spaceXs
        : 0.0;
    // Mute takes taps in the last of the pan row, so pan starts higher.
    final panReach =
        panOverhang > 0 &&
            joins(StripElement.mute) &&
            visible.indexOf(StripElement.mute) == panIndex + 1
        ? panOverhang + AppDesign.spaceXs
        : panOverhang;
    if (panOverhang > 0) {
      heights[StripElement.pan] =
          AppDesign.touchTarget -
          panOverhang +
          (tallerPan ? extraPanHeight : 0);
    }
    // Rebalance the actual available height, including on strips that
    // hide processing. Preserve every target and reserve minimum fader
    // travel before proportionally fitting any requested growth.
    final faces = {
      StripElement.mute: toggleHeight,
      StripElement.solo: toggleHeight,
    };
    if (!layout.showArtwork) {
      identityHeight = layout.showNumber ? AppDesign.spaceXl : 0;
      nameHeight = math.max(tapeHeight, AppDesign.touchTarget - identityHeight);
      heights[StripElement.nameplate] = identityHeight + nameHeight;
    }
    final limits =
        <StripElement, ({double least, double automatic, double most})>{};
    if (layout.sizes.isNotEmpty || editing) {
      final minIdentity = layout.showArtwork
          ? AppDesign.spaceXl
          : layout.showNumber
          ? AppDesign.spaceLg
          : 0.0;
      final minName = math.max(
        AppDesign.touchTarget,
        minIdentity + AppDesign.spaceXl,
      );
      final minimum = {
        StripElement.nameplate: minName,
        // Pan reaches into the last part, so its share comes on top.
        StripElement.processing: math.min(
          MixerProcessingRack.minimumHeight(previews),
          AppDesign.touchTarget + panOverhang,
        ),
        StripElement.pan: AppDesign.touchTarget - panOverhang,
        for (final row in const [StripElement.mute, StripElement.solo])
          row: keyHeight(row, AppDesign.touchTarget),
        StripElement.source: AppDesign.touchTarget,
        StripElement.automix: AppDesign.touchTarget,
        StripElement.sends: AppDesign.touchTarget * sends.length,
        StripElement.groups: AppDesign.touchTarget,
        StripElement.buttons: AppDesign.touchTarget,
      };
      final maximum = {
        StripElement.nameplate:
            AppDesign.controlHeight * (layout.showArtwork ? 3 : 2),
        StripElement.processing:
            AppDesign.controlHeight * (previews.length + 2),
        StripElement.pan: AppDesign.settingsRowHeight - panOverhang,
        StripElement.mute: AppDesign.settingsRowHeight,
        StripElement.solo: AppDesign.settingsRowHeight,
        StripElement.source: AppDesign.settingsRowHeight,
        StripElement.automix: AppDesign.settingsRowHeight,
        StripElement.sends: AppDesign.settingsRowHeight * sends.length,
        StripElement.groups: AppDesign.touchTarget * 2,
        StripElement.buttons: AppDesign.settingsRowHeight,
      };
      for (final MapEntry(key: el, value: height) in heights.entries) {
        limits[el] = (
          least: math.min(height, minimum[el]!),
          automatic: height,
          most: math.max(height, maximum[el]!),
        );
      }
      double adjust(StripElement el, double current, double lo, double hi) {
        final amount =
            (layout.adjustment(el) - layout.adjustment(StripElement.fader))
                .clamp(-1.0, 1.0);
        return current + ((amount < 0 ? lo : hi) - current) * amount.abs();
      }

      final growth = <StripElement, double>{};
      for (final el in visible.where(heights.containsKey)) {
        final base = heights[el]!;
        final requested = adjust(el, base, minimum[el]!, maximum[el]!);
        heights[el] = math.min(base, requested);
        if (requested > base) growth[el] = requested - base;
      }
      final available = math.max(
        0.0,
        box.maxHeight - fixedHeight() - rowSpacing() - minimumFaderHeight,
      );
      final total = growth.values.fold<double>(0, (a, b) => a + b);
      if (total > 0) {
        final scale = math.min(1.0, available / total);
        for (final entry in growth.entries) {
          heights[entry.key] = heights[entry.key]! + entry.value * scale;
        }
      }
      final nameRoom = heights[StripElement.nameplate]!;
      final delta = nameRoom - nameHeight - identityHeight;
      final iconShare = layout.showArtwork ? .6 : 0.0;
      identityHeight = (identityHeight + delta * iconShare).clamp(
        minIdentity,
        nameRoom - AppDesign.spaceXl,
      );
      nameHeight = nameRoom - identityHeight;
      for (final el in faces.keys.toList()) {
        faces[el] = math.min(
          (heights[el] ?? heights[StripElement.mute]!) - AppDesign.spaceSm,
          adjust(
            el,
            toggleHeight,
            AppDesign.actionDenseHeight,
            AppDesign.settingsRowHeight - AppDesign.spaceSm,
          ),
        );
      }
      panHeight = math.min(
        heights[StripElement.pan]! - AppDesign.spaceXs,
        adjust(
          StripElement.pan,
          panHeight,
          AppDesign.spaceLg,
          AppDesign.controlHeight,
        ),
      );
    }
    final fader = visible.indexOf(StripElement.fader);
    final gaps = [for (final (index, _) in visible.indexed) gapBefore(index)];
    double sum(int from, int to) =>
        [for (var i = from; i < to; i++) gaps[i] + (heights[visible[i]] ?? 0)]
            .fold(0, (a, b) => a + b);
    final content = fixedHeight() + rowSpacing();
    final above = sum(0, fader) + gaps[fader];
    return StripPlan._(
      layout: layout,
      visible: visible,
      heights: heights,
      previews: previews,
      sends: sends,
      noRoom: noRoom,
      paired: paired,
      muteOnly: muteOnly,
      roomy: roomy,
      minimumFaderHeight: minimumFaderHeight,
      identityHeight: identityHeight,
      nameHeight: nameHeight,
      nameFontSize: nameFontSize,
      panHeight: panHeight,
      panOverhang: panOverhang,
      panReach: panReach,
      meterLane: meterLane,
      faces: faces,
      limits: limits,
      nameSize: tallIdentity
          ? StripNameSize.tall
          : largerIdentity
          ? StripNameSize.large
          : roomy
          ? StripNameSize.roomy
          : StripNameSize.small,
      gaps: gaps,
      above: above,
      below: content - barHeight - above,
      least: content + minimumFaderHeight,
    );
  }
}

/// The rows that share the panel of the fader: all up to the name.
Set<StripElement> joinedStripRows(List<StripElement> rows) {
  final fader = rows.indexOf(StripElement.fader);
  bool key(StripElement row) => row != StripElement.nameplate;
  return {
    ...rows.take(fader).toList().reversed.takeWhile(key),
    StripElement.fader,
    ...rows.skip(fader + 1).takeWhile(key),
  };
}
