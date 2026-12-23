import '../../widgets/channel_name_editor.dart';

import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals, setEquals;
import 'package:material_ui/material_ui.dart';

import '../../core/name_action.dart';
import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../../state/app_store.dart' show StripParts;
import '../controller.dart';
import '../../screens/channel.dart' show ChannelTab;
import '../geometry.dart';
import '../design.dart' show MixerStripMetrics, mixerBox, mixerType;
import '../strip_layout.dart';
import 'custom_button.dart';
import 'fader.dart';
import 'gain_faders.dart';
import 'hold_to_edit.dart';
import 'layout_gestures.dart';
import 'nameplate.dart';
import 'pan.dart';
import 'processing.dart';
import 'strip_parts.dart';
import 'toggle.dart';

/// The rows that no strip of the page has anything in. They are left out on
/// all of them, so what is left lines up.
class StripRows extends InheritedWidget {
  final Set<StripElement> empty;
  const StripRows({super.key, required this.empty, required super.child});

  static Set<StripElement>? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<StripRows>()?.empty;

  @override
  bool updateShouldNotify(StripRows oldWidget) =>
      !setEquals(empty, oldWidget.empty);
}

/// Stands in for a saved channel this mixer has no input for. It keeps the
/// channel's place in the layout and has no controls.
class UnavailableStrip extends StatelessWidget {
  final MixerChannel channel;
  const UnavailableStrip({super.key, required this.channel});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Semantics(
      container: true,
      label: '${channel.name}, ${channel.unavailable}',
      excludeSemantics: true,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: palette.background,
          border: Border(
            right: BorderSide(
              color: palette.stripDivider,
              width: palette.stripDividerWidth,
            ),
          ),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: Column(
            children: [
              Expanded(
                child: Center(
                  child: Text(
                    channel.unavailable ?? '',
                    textAlign: TextAlign.center,
                    style: mixerType(context, 12, color: palette.mutedText),
                  ),
                ),
              ),
              Text(
                channel.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: mixerType(context, 12, color: palette.mutedText),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Where a row is on a strip, and the heights it can be given.
typedef StripRow = ({Rect rect, double least, double automatic, double most});

/// What an edit puts over a strip. [room] is the height the fader can give up,
/// and [scrolls] tells that the rows do not all fit.
class StripEdit {
  final LayoutGestures gestures;
  final Widget Function(
    Map<StripElement, StripRow> rows, {
    required double room,
    required bool scrolls,
  })
  overlay;
  const StripEdit({required this.gestures, required this.overlay});
}

/// The same strip composition serves every layout. Only density and available
/// space change; controls and callbacks never have a mobile/desktop fork.
///
/// Live control state (fader/mute/pan/solo) arrives via the controller's
/// per-strip notifiers: each control rebuilds from its own
/// [ValueListenableBuilder] so a fader drag wakes one strip, never the
/// shell or sibling strips. The [MixerChannel] snapshot still carries
/// structural identity (key/name/artwork/selection/meter/params).
class MixerStrip extends StatefulWidget {
  final MixerChannel channel;
  final MixerController controller;
  final VoidCallback onOpen;
  final String? Function(ChannelTab)? onOpenProcessing;
  final ValueChanged<BuildContext>? onOpenAt;
  final int? identityChannel;
  final ValueChanged<MixerReadoutControl>? onControlFocus;
  final bool compact;
  final bool Function()? personalMixValid;

  /// Beside the page of its channel, where Solo keeps a row of its own.
  final bool alone;

  /// The fader sets the input gain. The rest of the strip stays as it is.
  final bool gain;

  /// Set during an edit. The strip then takes no input.
  final StripEdit? edit;

  const MixerStrip({
    super.key,
    required this.channel,
    required this.controller,
    this.onControlFocus,
    this.compact = false,
    this.personalMixValid,
    this.alone = false,
    this.gain = false,
    this.edit,
    required this.onOpen,
    this.onOpenProcessing,
    this.onOpenAt,
    this.identityChannel,
  });
  @override
  State<MixerStrip> createState() => _MixerStripState();
}

class _MixerStripState extends State<MixerStrip> {
  MixerChannel get channel => widget.channel;
  MixerController get controller => widget.controller;
  VoidCallback get onOpen => widget.onOpen;
  ValueChanged<BuildContext>? get onOpenAt => widget.onOpenAt;
  int? get identityChannel => widget.identityChannel;
  ValueChanged<MixerReadoutControl>? get onControlFocus =>
      widget.onControlFocus;
  bool get compact => widget.compact;

  void _openProcessing(ChannelTab tab) {
    final open = widget.onOpenProcessing;
    if (open == null) {
      widget.onOpen();
    } else {
      final error = open(tab);
      if (error != null) showConsoleFeedback(context, error);
    }
  }

  @override
  Widget build(BuildContext context) {
    final page = StripRows.of(context);
    return ValueListenableBuilder<int>(
      valueListenable: controller.store.controlReadyNote(channel.channel ?? -1),
      builder: (context, ready, _) => _buildStrip(
        ready,
        page ??
            // Until the mixer says what it has, all may be there.
            (controller.store.engine.capsReady
                ? controller.emptyRows(
                    [channel],
                    personal: widget.personalMixValid != null,
                  )
                : const {}),
      ),
    );
  }

  Widget _buildStrip(int ready, Set<StripElement> empty) => LayoutBuilder(
    builder: (context, box) {
      final g = MixerGeometry(phone: compact, height: box.maxHeight);
      final personal = widget.personalMixValid != null;
      final kind = controller.stripKind(channel);
      final saved = personal
          // The master has the rows of the channels, so the scales line up.
          ? controller.setup.strip(StripKind.input)
          : controller.stripLayout(kind);
      final chosen = personal
          ? saved.copyWith(
              visible: {
                StripElement.fader,
                StripElement.nameplate,
                StripElement.mute,
                if (saved.showMeter) StripElement.meter,
                if (saved.shows(StripElement.pan) && controller.personalPan)
                  StripElement.pan,
              },
              showArtwork: false,
              showNumber: false,
            )
          : saved;
      // On a phone on its side the height goes to the fader: no icon, and one
      // row for Mute, with Solo in it only where that was chosen.
      final short = box.maxHeight < AppDesign.shortHeight;
      final layout = short
          ? chosen
                .copyWith(showArtwork: false)
                .withVisibility(
                  StripElement.solo,
                  (chosen.soloSideways || widget.alone) &&
                      chosen.shows(StripElement.solo),
                )
          : chosen;
      final ch = channel;
      final shortSurface = box.maxHeight < 800;
      final gap = shortSurface ? AppDesign.spaceXs : AppDesign.spaceSm;
      final previews = {...layout.previews};
      final chosenSends = controller.stripSends(layout);
      var sends = chosenSends;
      final fullRackHeight = (g.rackH * (3 / layout.faderWeight).clamp(.6, 1.5))
          .clamp(
            MixerProcessingRack.fullMinHeight +
                (layout.showGainValue ? AppDesign.spaceMd : 0),
            AppDesign.controlHeight * 5,
          );
      final heights = <StripElement, double>{
        StripElement.processing:
            previews.length == StripLayout.fullPreview.length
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
          if (!empty.contains(row)) row,
      ];
      if (sends.isEmpty) visible.remove(StripElement.sends);
      // The cap needs room at both ends of the rail. Keep a usable well
      // while still allowing the compact dynamics rack at short heights.
      // Rows someone added may take more of the travel than the usual ones.
      final added = visible.any((row) => row.optional);
      final paired =
          short &&
          !widget.alone &&
          visible.contains(StripElement.mute) &&
          visible.contains(StripElement.solo);
      if (paired) heights[StripElement.solo] = 0;
      // Halves of a narrow strip are too small to hit the right one. Mute
      // takes the row, and Solo is in the channel.
      // Follows [visible], which loses rows below where the height is short.
      bool joins(StripElement row) => _joinedRows(visible).contains(row);
      double keyHeight(StripElement row, double alone) =>
          joins(row) ? AppDesign.sectionKeyHeight : alone;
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
          (joins(StripElement.mute)
              ? AppDesign.spaceXs
              : AppDesign.spaceXs / 2);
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

      // Per-channel colour bar above the first row.
      const barHeight = AppDesign.spaceSm;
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
            heights[StripElement.processing] =
                MixerProcessingRack.minimumHeight(previews);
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
      if (widget.edit != null) {
        controller.edit.report(kind, {
          for (final row in layout.visibleOrder)
            if (!empty.contains(row) &&
                (!visible.contains(row) ||
                    muteOnly && row == StripElement.solo))
              row,
          if (sends.length < chosenSends.length) StripElement.sends,
          if (layout.shows(StripElement.processing) &&
              !empty.contains(StripElement.processing))
            for (final preview in layout.previews)
              if (!visible.contains(StripElement.processing) ||
                  !previews.contains(preview))
                preview,
        });
      }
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
          [StripElement.mute, StripElement.solo]
                  .where((row) => visible.contains(row) && !joins(row))
                  .length *
              extraToggleHeight;
      final roomy =
          // A width may not move the rows of a short strip.
          (short || box.maxWidth >= AppDesign.touchTarget * 2) &&
          !faderNeedsSpace(extraHeight);
      final largerIdentity =
          roomy &&
          !faderNeedsSpace(
            extraHeight +
                largerIdentityHeight -
                roomyIdentityHeight +
                largerNameReserve -
                roomyNameReserve,
          );
      final (baseIdentityHeight, tapeHeight, nameFontSize) = largerIdentity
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
        nameHeight = math.max(
          tapeHeight,
          AppDesign.touchTarget - identityHeight,
        );
        heights[StripElement.nameplate] = identityHeight + nameHeight;
      }
      final edit = widget.edit;
      final limits =
          <StripElement, ({double least, double automatic, double most})>{};
      if (layout.sizes.isNotEmpty || edit != null) {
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
      final fixed = fixedHeight();
      final spacing = rowSpacing();
      final contentHeight = math.max(
        box.maxHeight,
        fixed + spacing + minimumFaderHeight,
      );
      final joined = {
        ..._joinedRows(visible),
        if (paired && joins(StripElement.mute)) StripElement.solo,
      };
      final isMaster = ch.master;
      final chIndex = ch.channel;
      // What a strip does not have is not drawn. The row keeps its height, so
      // the faders line up.
      bool has(StripElement row) =>
          controller.stripHas(ch, row, personal: personal);
      final hasSolo = has(StripElement.solo);
      // The main strip has fewer rows than the channels beside it. What it
      // lacks above the fader makes its processing taller and what it lacks
      // below makes its name plate taller, so Mute and the scale stay in line.
      final spare = <StripElement, double>{};
      final gaps = <StripElement>{};
      final left = {
        if (isMaster)
          for (final row in visible)
            if (!has(row) &&
                !(paired && row == StripElement.mute && hasSolo))
              row,
      };
      if (left.isNotEmpty) {
        final fader = visible.indexOf(StripElement.fader);
        final rack = visible.indexOf(StripElement.processing);
        final plate = visible.indexOf(StripElement.nameplate);
        for (final (index, row) in visible.indexed) {
          if (!left.contains(row)) continue;
          bool open(int from, int to) =>
              visible.sublist(from, to).every(left.contains);
          bool next(int to) =>
              to >= 0 &&
              (index > to ? open(to + 1, index) : open(index, to));
          final to = index > fader
              ? (next(plate) ? StripElement.nameplate : null)
              : rack < fader &&
                    !left.contains(StripElement.processing) &&
                    next(rack)
              ? StripElement.processing
              : null;
          // With neither beside it the place stays empty.
          if (to == null) {
            gaps.add(row);
          } else {
            spare[to] = (spare[to] ?? 0) + (heights[row] ?? 0);
          }
        }
      }
      final positions = <StripElement, Rect>{};
      var y = barHeight;
      for (final (index, element) in visible.indexed) {
        y += gapBefore(index);
        if (left.contains(element)) {
          if (gaps.contains(element)) y += heights[element] ?? 0;
          continue;
        }
        final height =
            (element == StripElement.fader
                ? contentHeight - fixed - spacing
                : heights[element] ?? 0) +
            (spare[element] ?? 0);
        final row = Rect.fromLTWH(0, y, box.maxWidth, height);
        if (paired && element == StripElement.mute) {
          final alone = muteOnly || !hasSolo;
          // Each half has an inset of its own; one gap between them is enough.
          positions[element] = alone
              ? row
              : Rect.fromLTWH(0, y, half(), height);
          if (!alone) {
            positions[StripElement.solo] = Rect.fromLTWH(
              row.width - half(),
              y,
              half(),
              height,
            );
          }
        } else {
          positions[element] = row;
        }
        y += height;
      }
      // The rows next to the fader are sections of its panel.
      final sections = [
        for (final row in joined)
          if (has(row)) ?positions[row]?.deflateX(AppDesign.spaceXs),
      ];
      final panel = sections.reduce((a, b) => a.expandToInclude(b));
      BorderRadius? corners(StripElement row) {
        final rect = positions[row]?.deflateX(AppDesign.spaceXs);
        if (rect == null || !joined.contains(row)) return null;
        Radius at(bool corner) => corner ? MixerPanel.corner : Radius.zero;
        final top = rect.top == panel.top, bottom = rect.bottom == panel.bottom;
        final left = rect.left == panel.left, right = rect.right == panel.right;
        return BorderRadius.only(
          topLeft: at(top && left),
          topRight: at(top && right),
          bottomLeft: at(bottom && left),
          bottomRight: at(bottom && right),
        );
      }

      final palette = ConsolePalette.of(context);
      Widget place(
        StripElement element,
        Widget child, {
        double leadingHitInset = 0,
        double inset = AppDesign.spaceXs,
        bool live = false,
        bool reaches = false,
      }) {
        if (!has(element)) {
          child = const SizedBox.shrink();
        } else if (joined.contains(element)) {
          child = PanelSection(
            child: switch (corners(element)) {
              // Pan reaches into the row above it.
              final corners?
                  when corners != BorderRadius.zero && leadingHitInset == 0 =>
                ClipRRect(
                borderRadius: corners,
                child: child,
              ),
              _ => child,
            },
          );
        }
        if (live) child = _LiveControl(child: child);
        // Hidden rows must stay positioned children. A plain zero-size
        // child would be a non-positioned Stack child, and the Stack would
        // then size itself to that child whenever its width is loose (the
        // edit item and the strip's own scroll fallback both do that),
        // collapsing the whole body to zero width.
        final rect = positions[element];
        if (rect == null) {
          return const Positioned.fill(child: SizedBox.shrink());
        }
        if (edit != null) {
          return EditRowSlot(
            key: ValueKey(element),
            gestures: edit.gestures,
            kind: kind,
            row: element,
            lead: leadingHitInset,
            rect: Rect.fromLTWH(
              rect.left + inset,
              rect.top,
              rect.width - 2 * inset,
              rect.height,
            ),
            child: child,
          );
        }
        // A low key takes taps in a little of the empty space around it.
        final reach = reaches && has(element) && joined.contains(element)
            ? math.max(0.0, (AppDesign.touchTarget - rect.height) / 2)
            : 0.0;
        if (reach > 0) child = TapReach(reach: reach, child: child);
        return Positioned(
          left: rect.left + inset,
          width: rect.width - inset * 2,
          top: rect.top - leadingHitInset - reach,
          height: rect.height + leadingHitInset + 2 * reach,
          child: child,
        );
      }

      // Centre the artwork between the painted key edge and the tape.
      // Half of the key’s unused height is below its painted face.
      final nameIndex = visible.indexOf(StripElement.nameplate);
      final above = nameIndex > 0 ? visible[nameIndex - 1] : null;
      final artworkLift = faces.containsKey(above) && !joined.contains(above)
          ? ((heights[above]! - faces[above]!) / 4).clamp(
              0.0,
              AppDesign.spaceXs,
            )
          : 0.0;
      Widget part(bool Function(int) has, Widget Function() build) =>
          isMaster || personal || chIndex == null || !has(chIndex)
          ? const SizedBox.shrink()
          : build();
      // Not on what a hand rests on: levels, pan, Mute, Solo and own buttons.
      Widget hold(StripElement row, Widget child) => personal || edit != null
          ? child
          : HoldToEdit(
              controller: controller,
              onEdit: () => controller.edit.beginAtRow(ch, row),
              child: child,
            );
      final rows = <StripElement, Widget>{
        StripElement.processing: place(
          StripElement.processing,
          hold(
            StripElement.processing,
            IgnorePointer(
              ignoring: personal,
              child: ExcludeSemantics(
                excluding: personal,
                child: MixerProcessingCell(
                  channel: ch,
                  controller: controller,
                  previews: previews,
                  showPhantom: layout.showPhantom,
                  showGainValue: layout.showGainValue,
                  roomy: roomy,
                  onOpen: _openProcessing,
                ),
              ),
            ),
          ),
        ),
        StripElement.pan: place(
          StripElement.pan,
          MixerPanCell(
            personalMixValid: widget.personalMixValid,
            channel: ch,
            controller: controller,
            ready: ready,
            faceHeight: panHeight,
            leadingHitInset: panReach,
            onMeterTap:
                !personal &&
                    panOverhang > 0 &&
                    controller.hasProcessor(ch, meterLane!)
                ? () => _openProcessing(
                    MixerProcessingRack.isCompact(
                          previews,
                          heights[StripElement.processing]!,
                        )
                        ? MixerProcessingRack.entry(controller, ch, previews)
                        : meterLane,
                  )
                : null,
            onControlFocus: onControlFocus,
          ),
          leadingHitInset: panReach,
          live: true,
        ),
        // A strip without these keeps their height, so the faders line up.
        StripElement.source: place(
          StripElement.source,
          part(
            controller.store.stripHasSource,
            () => hold(
              StripElement.source,
              StripSourceCell(
                channel: ch,
                store: controller.store,
                onTap: () => _openProcessing(ChannelTab.input),
              ),
            ),
          ),
        ),
        StripElement.automix: place(
          StripElement.automix,
          part(
            controller.store.stripHasAutomix,
            () => hold(
              StripElement.automix,
              StripAutomixCell(
                channel: ch,
                store: controller.store,
                onTap: () => _openProcessing(ChannelTab.input),
              ),
            ),
          ),
        ),
        StripElement.groups: place(
          StripElement.groups,
          part(
            controller.store.stripHasGroups,
            () => hold(
              StripElement.groups,
              StripGroupsCell(
                channel: ch,
                store: controller.store,
                onTap: () => _openProcessing(ChannelTab.input),
              ),
            ),
          ),
        ),
        StripElement.buttons: place(
          StripElement.buttons,
          part(
            (_) => true,
            () => Center(
              child: StripButtonCell(
                controller: controller,
                channel: ch,
                editing: edit != null,
              ),
            ),
          ),
        ),
        StripElement.sends: place(
          StripElement.sends,
          part(
            (index) => sends.any(
              (send) => controller.store.stripHasSend(index, send.key),
            ),
            () => StripSendsCell(
              channel: ch,
              store: controller.store,
              sends: sends,
              onTap: () => _openProcessing(ChannelTab.input),
              onTouch: () => controller.select(ch),
            ),
          ),
        ),
        StripElement.fader: place(
          StripElement.fader,
          live: true,
          widget.gain && !isMaster
              // Without a gain the well stays empty in its place.
              ? !GainFaderCell.applies(controller, ch)
                    ? const SizedBox.expand()
                    : GainFaderCell(
                        key: ValueKey((ch.key, controller.stripLayer)),
                        channel: ch,
                        controller: controller,
                        compact: compact,
                        showMeter: layout.showMeter,
                        showScale: layout.showScale,
                        markPhantom:
                            !visible.contains(StripElement.processing) ||
                            !previews.contains(StripPreview.gain) ||
                            !layout.showPhantom,
                      )
              : MixerFaderCell(
            personalMixValid: widget.personalMixValid,
            channel: ch,
            controller: controller,
            ready: ready,
            compact: compact,
            showMeter: layout.showMeter,
            showScale: layout.showScale,
            framed: false,
            onControlFocus: onControlFocus,
          ),
        ),
        // Over the fader, whose space they reach into.
        StripElement.mute: place(
          StripElement.mute,
          MixerToggleCell(
            personalMixValid: widget.personalMixValid,
            channel: ch,
            controller: controller,
            kind: MixerToggleKind.mute,
            ready: ready,
            visualHeight: faces[StripElement.mute]!,
            section: corners(StripElement.mute),
          ),
          reaches: true,
        ),
        StripElement.solo: place(
          StripElement.solo,
          MixerToggleCell(
            personalMixValid: widget.personalMixValid,
            channel: ch,
            controller: controller,
            kind: MixerToggleKind.solo,
            ready: ready,
            visualHeight: faces[StripElement.solo]!,
            section: corners(StripElement.solo),
          ),
          reaches: true,
        ),
        StripElement.nameplate: place(
          StripElement.nameplate,
          inset: 0,
          MixerNameplate(
            // A gesture never ends on the channel of another page.
            key: ValueKey(controller.stripLayer),
            channel: ch,
            members: controller.linkedMembers(ch),
            showArtwork: layout.showArtwork && ch.showsArtwork,
            showNumber: layout.showNumber,
            iconHeight:
                identityHeight + (spare[StripElement.nameplate] ?? 0),
            artworkLift: artworkLift,
            nameHeight: nameHeight,
            nameOffset:
                identityHeight + (spare[StripElement.nameplate] ?? 0),
            fontSize: nameFontSize,
            compact: compact,
            onSelect: () => controller.select(ch),
            onOpen: onOpen,
            onOpenAt: onOpenAt,
            opens: isMaster ? 'choose a mix' : null,
            readOnly: personal,
            onRename: personal ? null : _nameplateRename(isMaster, chIndex),
            // The name of the master chooses the mix.
            gestures: isMaster
                ? (
                    tap: standardNameGestures.tap,
                    doubleTap: NameAction.none,
                    hold: NameAction.layout,
                  )
                : PrefsService.instance.nameGestures,
            onEditLayout: () {
              if (!controller.canHoldToEdit) return;
              controller.edit.beginAtRow(ch, StripElement.nameplate);
            },
            onChoose: isMaster ? null : () => controller.choice.start(ch.key),
            onMute: () => toggleStripMute(context, controller, ch, ready),
            onSolo: () => toggleStripSolo(context, controller, ch, ready),
          ),
        ),
      };
      final lift = edit?.gestures.row.value;
      final lifted = lift?.kind == kind ? lift?.row : null;
      final content = ColoredBox(
        // The master strip sits on a lighter neutral surface; no hue.
        color: isMaster
            ? palette.masterBody
            : palette.background,
        child: DecoratedBox(
          decoration: BoxDecoration(
            border: Border(
              right: BorderSide(
                color: palette.stripDivider,
                width: palette.stripDividerWidth,
              ),
            ),
          ),
          child: Stack(
            children: [
              Positioned(
                left: 0,
                right: 0,
                top: 0,
                height: barHeight,
                child: ColoredBox(
                  color: mixerTapeColor(ConsolePalette.of(context), ch),
                ),
              ),
              Positioned.fromRect(
                rect: panel,
                child: DecoratedBox(
                  decoration: MixerPanel.surface(palette, master: isMaster),
                ),
              ),
              for (final MapEntry(key: row, value: child) in rows.entries)
                if (row != lifted) child,
              Positioned.fromRect(
                rect: panel,
                child: IgnorePointer(
                  child: CustomPaint(
                    painter: _PanelLines(palette, [
                      for (final rect in sections) rect.shift(-panel.topLeft),
                    ]),
                    child: DecoratedBox(
                      decoration: MixerPanel.outline(
                        palette,
                        selected: ch.selected,
                      ),
                    ),
                  ),
                ),
              ),
              // This is what tells a locked strip from a live one.
              if (edit != null)
                Positioned.fill(
                  child: ColoredBox(
                    color: ConsolePalette.of(context).background
                        .withValues(alpha: .35),
                  ),
                ),
              ?rows[lifted],
            ],
          ),
        ),
      );
      if (edit != null) {
        final scrolls = contentHeight > box.maxHeight;
        final locked = Stack(
          children: [
            Positioned.fill(
              child: ExcludeFocus(
                child: ExcludeSemantics(child: IgnorePointer(child: content)),
              ),
            ),
            Positioned.fill(
              child: edit.overlay(
                {
                  for (final MapEntry(key: row, value: rect)
                      in positions.entries)
                    row: (
                      rect: rect,
                      least: switch (limits[row]?.least) {
                        final least? => least + (spare[row] ?? 0),
                        null => rect.height,
                      },
                      automatic: switch (limits[row]?.automatic) {
                        final automatic? => automatic + (spare[row] ?? 0),
                        null => rect.height,
                      },
                      most: switch (limits[row]?.most) {
                        final most? => most + (spare[row] ?? 0),
                        null => rect.height,
                      },
                    ),
                },
                room: math.max(
                  0,
                  (positions[StripElement.fader]?.height ?? 0) -
                      minimumFaderHeight,
                ),
                scrolls: scrolls,
              ),
            ),
          ],
        );
        return scrolls
            ? SingleChildScrollView(
                child: SizedBox(height: contentHeight, child: locked),
              )
            : locked;
      }
      return contentHeight > box.maxHeight
          ? SingleChildScrollView(
              child: SizedBox(height: contentHeight, child: content),
            )
          : content;
    },
  );

  /// Rename is offered only where this connection exposes a name target.
  /// Outputs without one stay tappable but never open an editor they cannot
  /// commit to.
  void Function(BuildContext, Rect, {required bool icons})? _nameplateRename(
    bool isMaster,
    int? chIndex,
  ) {
    final index = identityChannel ?? chIndex;
    if (isMaster ||
        index == null ||
        controller.store.captureNameTarget(index) == null) {
      return null;
    }
    return (anchor, bounds, {required bool icons}) {
      final current = controller.store.captureNameTarget(index);
      if (current != null) {
        showChannelNameEditor(
          anchor,
          controller.store,
          current,
          anchorBounds: bounds,
          icons: icons,
          onOpen: onOpen,
          onChoose: widget.alone
              ? null
              : () => controller.choice.start(channel.key),
          muteLock: (
            locked: () => controller.muteLocked(channel),
            toggle: () => controller.setMuteLocked(
              channel,
              !controller.muteLocked(channel),
            ),
          ),
        );
      } else {
        showConsoleFeedback(
          context,
          'This output has no channel identity controls on this connection.',
        );
      }
    };
  }
}

/// The rows that share the panel of the fader: all up to the name.
Set<StripElement> _joinedRows(List<StripElement> rows) {
  final fader = rows.indexOf(StripElement.fader);
  bool key(StripElement row) => row != StripElement.nameplate;
  return {
    ...rows.take(fader).toList().reversed.takeWhile(key),
    StripElement.fader,
    ...rows.skip(fader + 1).takeWhile(key),
  };
}

extension on Rect {
  Rect deflateX(double by) =>
      Rect.fromLTRB(left + by, top, right - by, bottom);
}

/// Hairlines between the sections of a panel.
class _PanelLines extends CustomPainter {
  final ConsolePalette palette;
  final List<Rect> sections;
  const _PanelLines(this.palette, this.sections);

  @override
  void paint(Canvas canvas, Size size) {
    for (final rect in sections) {
      if (rect.top > 0) {
        mixerBox(
          canvas,
          Rect.fromLTWH(rect.left, rect.top - .5, rect.width, 1),
          palette.line,
        );
      }
      if (rect.left > 0) {
        mixerBox(
          canvas,
          Rect.fromLTWH(rect.left - .5, rect.top, 1, rect.height),
          palette.line,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_PanelLines old) =>
      old.palette != palette || !listEquals(old.sections, sections);
}

/// A control whose value can change many times a second. Anything that rebuilds
/// below a [LayoutBuilder] lays that builder out and paints it again, which here
/// is the whole strip. With a builder and a boundary of its own, only this
/// control is painted.
class _LiveControl extends StatelessWidget {
  final Widget child;
  const _LiveControl({required this.child});

  @override
  Widget build(BuildContext context) =>
      RepaintBoundary(child: LayoutBuilder(builder: (context, _) => child));
}
