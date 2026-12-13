import '../../widgets/inline_feedback.dart';
import '../../settings/prefs.dart';
import '../../widgets/channel_name_editor.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../geometry.dart';
import '../design.dart' show MixerStripMetrics;
import '../strip_layout.dart';
import 'fader.dart';
import 'nameplate.dart';
import 'pan.dart';
import 'processing.dart';
import 'toggle.dart';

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
  final String? Function()? onOpenProcessing;
  final ValueChanged<BuildContext>? onOpenAt;
  final int? identityChannel;
  final ValueChanged<MixerReadoutControl>? onControlFocus;
  final bool compact;
  final bool Function()? personalMixValid;

  final double bottomInset;
  const MixerStrip({
    super.key,
    required this.channel,
    required this.controller,
    this.onControlFocus,
    this.compact = false,
    this.personalMixValid,
    this.bottomInset = 0,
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
  double get bottomInset => widget.bottomInset;
  final _feedback = InlineFeedbackController();
  @override
  void dispose() {
    _feedback.dispose();
    super.dispose();
  }

  void _openProcessing() {
    final open = widget.onOpenProcessing;
    if (open == null) {
      widget.onOpen();
    } else {
      final error = open();
      if (error != null) _feedback.show(error);
    }
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<int>(
    valueListenable: controller.store.controlReadyNote(channel.channel ?? -1),
    builder: (context, ready, _) => _buildStrip(ready),
  );

  Widget _buildStrip(int ready) => LayoutBuilder(
    builder: (context, box) {
      final g = MixerGeometry(
        phone: compact,
        width: box.maxWidth,
        height: box.maxHeight,
      );
      final saved = PrefsService.instance.stripLayout;
      final personal = widget.personalMixValid != null;
      final layout = personal && !channel.master
          ? saved.copyWith(
              visible: {
                StripElement.fader,
                StripElement.nameplate,
                StripElement.mute,
                if (saved.showMeter) StripElement.meter,
                if (saved.shows(StripElement.pan) && ready & 4 != 0)
                  StripElement.pan,
              },
              showArtwork: false,
              showNumber: false,
            )
          : saved;
      final ch = channel;
      final shortSurface = box.maxHeight < 800;
      final gap = shortSurface ? AppDesign.spaceXs : AppDesign.spaceSm;
      final previews = {...layout.previews};
      final fullRackHeight = (g.rackH * (3 / layout.faderWeight).clamp(.6, 1.5))
          .clamp(MixerProcessingRack.fullMinHeight, 120.0);
      final heights = <StripElement, double>{
        StripElement.processing:
            previews.length == StripLayout.fullPreview.length
            ? fullRackHeight
            : MixerProcessingRack.minimumHeight(previews),
        StripElement.pan: AppDesign.touchTarget,
        StripElement.mute: AppDesign.touchTarget,
        StripElement.solo: AppDesign.touchTarget,
        StripElement.nameplate:
            AppDesign.space2xl + AppDesign.spaceXl + bottomInset,
      };
      final visible = [...layout.visibleOrder];
      // The cap needs room at both ends of the rail. Keep a usable well
      // while still allowing the compact dynamics rack at short heights.
      var minimumFaderHeight = math.max(200.0, box.maxHeight * .45);
      double fixedHeight() =>
          visible.fold<double>(0, (sum, el) => sum + (heights[el] ?? 0));
      // Pan and the toggles already have clear space inside their
      // touch rows. Only add a gap between rows whose paint fills the box.
      bool hasPaintInset(StripElement element) =>
          element == StripElement.pan ||
          element == StripElement.mute ||
          element == StripElement.solo;
      double gapBefore(int index) {
        if (hasPaintInset(visible[index])) return 0;
        if (index == 0) return AppDesign.spaceSm;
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
        for (final part in [StripPreview.gain, StripPreview.dynamics]) {
          if (!faderNeedsSpace() || previews.length == 1) break;
          if (previews.remove(part)) {
            heights[StripElement.processing] =
                MixerProcessingRack.minimumHeight(previews);
          }
        }
        if (faderNeedsSpace()) visible.remove(StripElement.processing);
      }
      // Pan is secondary to level control on the shortest surfaces; it is
      // still accessible by opening the channel. Mute and Solo stay at hand.
      if (faderNeedsSpace()) {
        visible.remove(StripElement.pan);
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
          (visible.contains(StripElement.mute) ? extraToggleHeight : 0) +
          (visible.contains(StripElement.solo) ? extraToggleHeight : 0);
      final roomy =
          box.maxWidth >= AppDesign.touchTarget * 2 &&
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
      // The full rack has two insets of extra graph height above the
      // minimum EQ target. Use them around the artwork on wider strips.
      final extraArtworkPadding =
          roomy &&
              previews.length == StripLayout.fullPreview.length &&
              visible.contains(StripElement.processing)
          ? AppDesign.spaceXs
          : 0.0;
      final artworkSpace = extraArtworkPadding * 2;
      var identityHeight = baseIdentityHeight + artworkSpace;
      // Tape grows by the system bottom inset so names clear the nav bar.
      var nameHeight = tapeHeight + bottomInset;
      if (roomy) {
        heights[StripElement.processing] =
            heights[StripElement.processing]! - artworkSpace;
        heights[StripElement.nameplate] = identityHeight + nameHeight;
        heights[StripElement.mute] = AppDesign.controlHeight;
        heights[StripElement.solo] = AppDesign.controlHeight;
      }
      final toggleHeight = roomy
          ? AppDesign.actionLargeHeight
          : shortSurface
          ? AppDesign.actionDenseHeight
          : AppDesign.actionCompactHeight;
      final panIndex = visible.indexOf(StripElement.pan);
      // Extend Pan's drag area into the meter lane above it. A tap in
      // that lane still opens processing. EQ and the toggles stay separate.
      final sharesMeterLane =
          panIndex > 0 &&
          visible[panIndex - 1] == StripElement.processing &&
          previews.contains(StripPreview.dynamics);
      const extraPanHeight = AppDesign.space2xl - AppDesign.spaceXl;
      final tallerPan =
          roomy &&
          panIndex >= 0 &&
          !faderNeedsSpace(sharesMeterLane ? extraPanHeight : 0);
      var panHeight = tallerPan ? AppDesign.space2xl : AppDesign.spaceXl;
      final panOverhang = sharesMeterLane
          ? AppDesign.touchTarget - AppDesign.spaceXl - AppDesign.spaceXs
          : 0.0;
      if (panOverhang > 0) {
        heights[StripElement.processing] =
            heights[StripElement.processing]! + panOverhang;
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
        nameHeight =
            math.max(tapeHeight, AppDesign.touchTarget - identityHeight) +
            bottomInset;
        heights[StripElement.nameplate] = identityHeight + nameHeight;
      }
      if (layout.sizes.isNotEmpty) {
        final minIdentity = layout.showArtwork
            ? AppDesign.spaceXl
            : layout.showNumber
            ? AppDesign.spaceLg
            : 0.0;
        final minName =
            math.max(AppDesign.touchTarget, minIdentity + AppDesign.spaceXl) +
            bottomInset;
        final minimum = {
          StripElement.nameplate: minName,
          StripElement.processing:
              MixerProcessingRack.minimumHeight(previews) + panOverhang,
          StripElement.pan: AppDesign.touchTarget - panOverhang,
          StripElement.mute: AppDesign.touchTarget,
          StripElement.solo: AppDesign.touchTarget,
        };
        final maximum = {
          StripElement.nameplate:
              AppDesign.controlHeight * (layout.showArtwork ? 3 : 2) +
              bottomInset,
          StripElement.processing:
              AppDesign.controlHeight * (previews.length + 2),
          StripElement.pan: AppDesign.settingsRowHeight - panOverhang,
          StripElement.mute: AppDesign.settingsRowHeight,
          StripElement.solo: AppDesign.settingsRowHeight,
        };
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
        final nameRoom = heights[StripElement.nameplate]! - bottomInset;
        final delta = nameRoom - nameHeight + bottomInset - identityHeight;
        final iconShare = layout.showArtwork ? .6 : 0.0;
        identityHeight = (identityHeight + delta * iconShare).clamp(
          minIdentity,
          nameRoom - AppDesign.spaceXl,
        );
        nameHeight = nameRoom - identityHeight + bottomInset;
        for (final el in faces.keys) {
          faces[el] = math.min(
            heights[el]! - AppDesign.spaceSm,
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
      // Keep the shared processing and pan sizing aligned with the input
      // strips. Give the missing main Solo row to the fader instead.
      if (ch.master && !controller.store.showMasterSolo) {
        visible.remove(StripElement.solo);
      }
      final fixed = fixedHeight();
      final spacing = rowSpacing();
      final contentHeight = math.max(
        box.maxHeight,
        fixed + spacing + minimumFaderHeight,
      );
      final positions = <StripElement, Rect>{};
      var y = barHeight;
      for (final (index, element) in visible.indexed) {
        y += gapBefore(index);
        final height = element == StripElement.fader
            ? contentHeight - fixed - spacing
            : heights[element] ?? 0;
        positions[element] = Rect.fromLTWH(0, y, box.maxWidth, height);
        y += height;
      }
      Widget place(
        StripElement element,
        Widget child, {
        double leadingHitInset = 0,
      }) {
        // Hidden rows must stay positioned children. A plain zero-size
        // child would be a non-positioned Stack child, and the Stack would
        // then size itself to that child whenever its width is loose (the
        // edit item and the strip's own scroll fallback both do that),
        // collapsing the whole body to zero width.
        if (!visible.contains(element)) {
          return const Positioned.fill(child: SizedBox.shrink());
        }
        final rect = positions[element];
        if (rect == null) {
          return const Positioned.fill(child: SizedBox.shrink());
        }
        const inset = AppDesign.spaceXs;
        return Positioned(
          left: inset,
          right: inset,
          top: rect.top - leadingHitInset,
          height: rect.height + leadingHitInset,
          child: child,
        );
      }

      final isMaster = ch.master;
      final chIndex = ch.channel;
      final content = ColoredBox(
        // The master strip sits on a lighter neutral surface; no hue.
        color: isMaster
            ? ConsolePalette.of(context).processingPanel
            : ConsolePalette.of(context).background,
        child: DecoratedBox(
          decoration: BoxDecoration(
            border: Border(
              right: BorderSide(color: ConsolePalette.of(context).stripDivider),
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
              place(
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
                      roomy: roomy,
                      dynamicsExtraHeight: panOverhang,
                      onOpen: _openProcessing,
                    ),
                  ),
                ),
              ),
              place(
                StripElement.pan,
                MixerPanCell(
                  personalMixValid: widget.personalMixValid,
                  channel: ch,
                  controller: controller,
                  ready: ready,
                  faceHeight: panHeight,
                  leadingHitInset: panOverhang,
                  onMeterTap: !personal && panOverhang > 0
                      ? _openProcessing
                      : null,
                  onControlFocus: onControlFocus,
                ),
                leadingHitInset: panOverhang,
              ),
              place(
                StripElement.mute,
                MixerToggleCell(
                  personalMixValid: widget.personalMixValid,
                  channel: ch,
                  controller: controller,
                  kind: MixerToggleKind.mute,
                  ready: ready,
                  visualHeight: faces[StripElement.mute]!,
                ),
              ),
              place(
                StripElement.fader,
                MixerFaderCell(
                  personalMixValid: widget.personalMixValid,
                  channel: ch,
                  controller: controller,
                  ready: ready,
                  compact: compact,
                  showMeter: layout.showMeter,
                  showScale: layout.showScale,
                  onControlFocus: onControlFocus,
                ),
              ),
              place(
                StripElement.solo,
                MixerToggleCell(
                  personalMixValid: widget.personalMixValid,
                  channel: ch,
                  controller: controller,
                  kind: MixerToggleKind.solo,
                  ready: personal ? 0 : ready,
                  visualHeight: faces[StripElement.solo]!,
                ),
              ),
              if (visible.contains(StripElement.nameplate))
                Positioned(
                  left: 0,
                  right: 0,
                  top: positions[StripElement.nameplate]?.top ?? 0,
                  height: positions[StripElement.nameplate]?.height ?? 0,
                  child: MixerNameplate(
                    channel: ch,
                    showArtwork: layout.showArtwork && ch.showsArtwork,
                    showNumber: layout.showNumber,
                    iconHeight: identityHeight,
                    artworkPadding: AppDesign.spaceXs + extraArtworkPadding,
                    nameHeight: nameHeight,
                    bottomInset: bottomInset,
                    nameOffset: identityHeight,
                    fontSize: nameFontSize,
                    allowNameWrap: layout.wrapName && roomy,
                    compact: compact,
                    onSelect: () => controller.select(ch),
                    onOpen: onOpen,
                    onOpenAt: onOpenAt,
                    readOnly: personal,
                    onRename: personal
                        ? null
                        : _nameplateRename(isMaster, chIndex),
                  ),
                ),
            ],
          ),
        ),
      );
      // Feedback scrolls after the strip instead of taking fader travel.
      return ValueListenableBuilder<String?>(
        valueListenable: _feedback,
        child: content,
        builder: (context, message, content) =>
            contentHeight > box.maxHeight || message != null
            ? SingleChildScrollView(
                child: Column(
                  children: [
                    SizedBox(height: contentHeight, child: content),
                    if (message != null)
                      Padding(
                        padding: const EdgeInsets.all(AppDesign.spaceXs),
                        child: Column(
                          children: [
                            Semantics(
                              liveRegion: true,
                              child: Text(
                                message,
                                style: TextStyle(
                                  color: ConsolePalette.of(context).text,
                                  fontSize: AppDesign.caption,
                                ),
                              ),
                            ),
                            ConsoleButton(
                              label: 'Dismiss',
                              variant: ConsoleButtonVariant.quiet,
                              onPressed: _feedback.clear,
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
              )
            : content!,
      );
    },
  );

  /// Rename is offered only where this connection exposes a name target.
  /// Outputs without one stay tappable but never open an editor they cannot
  /// commit to.
  void Function(BuildContext, Rect)? _nameplateRename(
    bool isMaster,
    int? chIndex,
  ) {
    if (isMaster) return null;
    final index = identityChannel ?? chIndex;
    final target = index == null
        ? null
        : controller.store.captureNameTarget(index);
    if (target == null) return null;
    return (anchor, bounds) {
      final current = index == null
          ? null
          : controller.store.captureNameTarget(index);
      if (current != null) {
        showChannelNameEditor(
          anchor,
          controller.store,
          current,
          anchorBounds: bounds,
        );
      } else {
        _feedback.show(
          'This output has no channel identity controls on this connection.',
        );
      }
    };
  }
}
