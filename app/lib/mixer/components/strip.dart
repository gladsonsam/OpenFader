import '../../widgets/channel_name_editor.dart';

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals, setEquals;
import 'package:material_ui/material_ui.dart';

import '../../core/name_action.dart';
import '../../core/timings.dart';
import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../../state/app_store.dart' show StripParts;
import '../controller.dart';
import '../../screens/channel.dart' show ChannelTab;
import '../design.dart' show mixerBox, mixerType;
import '../strip_layout.dart';
import 'custom_button.dart';
import 'fader.dart';
import 'gain_faders.dart';
import 'hold_to_edit.dart';
import 'layout_gestures.dart';
import 'nameplate.dart';
import 'pan.dart';
import 'processing.dart';
import 'strip_menu.dart';
import 'strip_parts.dart';
import 'strip_plan.dart';
import 'toggle.dart';

typedef _PlanBox = (BoxConstraints box, bool compact, bool alone, bool editing);

/// The plans that were worked out last. Strips of one type and size beside
/// each other have the same ones.
class _Plans {
  (int, int)? content;
  final kept =
      <
        ({
          List<StripLayout> layouts,
          _PlanBox box,
          Set<StripElement> absent,
          List<StripPlan> plans,
        })
      >[];
}

final _plans = Expando<_Plans>();

List<StripPlan> _keptPlans(
  MixerController controller,
  List<StripLayout> layouts,
  _PlanBox box,
  Set<StripElement> absent,
  List<StripPlan> Function() work,
) {
  final last = _plans[controller] ??= _Plans();
  // The sends of the mixer are part of a plan.
  final content = (controller.contentRevision, controller.store.contentRevision);
  if (last.content != content || last.kept.length >= 32) {
    last.content = content;
    last.kept.clear();
  }
  for (final entry in last.kept) {
    if (entry.box == box &&
        setEquals(entry.absent, absent) &&
        listEquals(entry.layouts, layouts)) {
      return entry.plans;
    }
  }
  final plans = work();
  last.kept.add((layouts: layouts, box: box, absent: absent, plans: plans));
  return plans;
}

/// The rows that no strip of the page has anything in now, as in a mix without
/// pan. The part beside them takes their height, so the fader and Mute stay
/// where they are. Rows in [absent] are nowhere on this mixer and left out.
class StripRows extends InheritedWidget {
  final Set<StripElement> empty, absent;
  const StripRows({
    super.key,
    required this.empty,
    required this.absent,
    required super.child,
  });

  static StripRows? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<StripRows>();

  @override
  bool updateShouldNotify(StripRows oldWidget) =>
      !setEquals(empty, oldWidget.empty) ||
      !setEquals(absent, oldWidget.absent);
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

  /// Leads to the names of all channels, where they can be changed.
  final VoidCallback? onAllNames;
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
    this.onAllNames,
    this.identityChannel,
  });
  @override
  State<MixerStrip> createState() => _MixerStripState();
}

class _MixerStripState extends State<MixerStrip> {
  MixerChannel get channel => widget.channel;
  MixerController get controller => widget.controller;

  /// Null where the page would only repeat the fader.
  VoidCallback? get onOpen =>
      controller.opens(channel) ? widget.onOpen : null;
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
      builder: (context, ready, _) {
        // Until the mixer says what it has, all may be there.
        final known = controller.store.engine.capsReady;
        final personal = widget.personalMixValid != null;
        final empty =
            page?.empty ??
            (known
                ? controller.emptyRows([channel], personal: personal)
                : const <StripElement>{});
        return _buildStrip(
          ready,
          empty,
          page?.absent ??
              (personal
                  ? empty
                  : known
                  ? controller.absentRows
                  : const {}),
        );
      },
    );
  }

  Widget _buildStrip(
    int ready,
    Set<StripElement> empty,
    Set<StripElement> absent,
  ) => LayoutBuilder(
    builder: (context, box) {
      final personal = widget.personalMixValid != null;
      final kind = controller.stripKind(channel);
      final saved = personal
          // The master has the rows of the channels, so the scales line up.
          ? controller.setup.strip(StripKind.input)
          : controller.stripRoom(kind);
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
      StripPlan plan(StripLayout layout, StripNameSize most) => StripPlan(
        layout,
        box,
        absent: absent,
        absentPreviews: controller.absentPreviews,
        sendsOf: controller.stripSends,
        compact: compact,
        alone: widget.alone,
        editing: widget.edit != null,
        most: most,
      );
      // All types of strip have the fader at the same height, also where their
      // layouts show other rows.
      final layouts = personal
          ? [chosen]
          : {
              chosen,
              for (final other in StripKind.values)
                controller.stripRoom(other),
            }.toList();
      final plans = _keptPlans(
        controller,
        layouts,
        (box, compact, widget.alone, widget.edit != null),
        absent,
        () => StripPlan.all(layouts, plan: plan),
      );
      final own = plans.first;
      double most(double Function(StripPlan) of) =>
          plans.map(of).reduce(math.max);
      final above = most((plan) => plan.above);
      final below = most((plan) => plan.below);
      final StripPlan(
        :layout,
        :visible,
        :heights,
        :sends,
        :paired,
        :muteOnly,
        :roomy,
        :minimumFaderHeight,
        :identityHeight,
        :nameHeight,
        :nameFontSize,
        :panHeight,
        :panOverhang,
        :panReach,
        :meterLane,
        :faces,
        :limits,
      ) = own;
      const barHeight = StripPlan.barHeight;
      final ch = channel;
      final edit = widget.edit;
      if (edit != null) {
        controller.edit.report(kind, {
          for (final row in own.noRoom)
            if (!empty.contains(row)) row,
          if (sends.length < controller.stripSends(layout).length)
            StripElement.sends,
          if (layout.shows(StripElement.processing) &&
              !absent.contains(StripElement.processing))
            for (final preview in layout.previews)
              if (!controller.absentPreviews.contains(preview) &&
                  (!visible.contains(StripElement.processing) ||
                      !own.previews.contains(preview)))
                preview,
        });
      }
      final contentHeight = [
        box.maxHeight,
        most((plan) => plan.least),
        barHeight + above + below + AppDesign.touchTarget * 2,
      ].reduce(math.max);
      final joined = {
        ...joinedStripRows(visible),
        if (paired && joinedStripRows(visible).contains(StripElement.mute))
          StripElement.solo,
      };
      final isMaster = ch.master;
      final chIndex = ch.channel;
      final members = personal || widget.alone || !controller.canSpill(ch)
          ? null
          : () {
              if (controller.spill?.id == ch.key) {
                controller.endSpill();
              } else {
                controller.startSpill(ControlGroupSpill(ch.key));
              }
            };
      // What a strip does not have is not drawn. The row keeps its height, so
      // the faders line up.
      // So does one that only the strips beside it show.
      final mine = personal ? chosen : controller.layoutOf(ch);
      final previews = {
        for (final part in own.previews)
          if (mine.previews.contains(part)) part,
      };
      // Beside others a part keeps the place it has on the fullest strip.
      final previewRoom = widget.alone ? previews : own.previews;
      final shownSends = {
        for (final send in controller.stripSends(mine)) send.key,
      };
      bool has(StripElement row) =>
          mine.shows(row) &&
          (row != StripElement.processing || previews.isNotEmpty) &&
          (row != StripElement.solo ||
              widget.alone ||
              mine.soloSideways ||
              box.maxHeight >= AppDesign.shortHeight) &&
          controller.stripHas(ch, row, personal: personal);
      final hasSolo = has(StripElement.solo);
      final half = StripPlan.half(
        box.maxWidth,
        joined: joined.contains(StripElement.mute),
      );
      // The main strip has fewer rows than the channels beside it, and a mix
      // can be without some. What is missing above the fader makes the
      // processing taller and what is missing below makes the name plate
      // taller, so Mute and the scale stay in line.
      final spare = <StripElement, double>{};
      final gaps = <StripElement>{};
      final left = {
        for (final row in visible)
          if ((isMaster ? !has(row) : empty.contains(row)) &&
              !(paired && row == StripElement.mute && hasSolo))
            row,
      };
      final fader = visible.indexOf(StripElement.fader);
      final rack = visible.indexOf(StripElement.processing);
      if (left.isNotEmpty) {
        final plate = visible.indexOf(StripElement.nameplate);
        for (final (index, row) in visible.indexed) {
          if (!left.contains(row)) continue;
          bool open(int from, int to) =>
              visible
                  .sublist(from, to)
                  // Rows that no strip has now move the others beside them.
                  .every((other) => left.contains(other)) ||
              empty.contains(row);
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
      // Another type of strip can have more above or under the fader.
      final start = above - own.above, end = below - own.below;
      final stretches =
          rack >= 0 &&
          rack < fader &&
          !left.contains(StripElement.processing);
      if (stretches) {
        spare[StripElement.processing] =
            (spare[StripElement.processing] ?? 0) + start;
      }
      if (visible.last == StripElement.nameplate) {
        spare[StripElement.nameplate] =
            (spare[StripElement.nameplate] ?? 0) + end;
      }
      final positions = <StripElement, Rect>{};
      var y = barHeight + (stretches ? 0 : start);
      for (final (index, element) in visible.indexed) {
        y += own.gaps[index];
        if (left.contains(element)) {
          if (gaps.contains(element)) y += heights[element] ?? 0;
          continue;
        }
        final height =
            (element == StripElement.fader
                ? contentHeight - barHeight - above - below
                : heights[element] ?? 0) +
            (spare[element] ?? 0);
        final row = Rect.fromLTWH(0, y, box.maxWidth, height);
        if (paired && element == StripElement.mute) {
          final alone = muteOnly || !hasSolo;
          // Each half has an inset of its own; one gap between them is enough.
          positions[element] = alone
              ? row
              : Rect.fromLTWH(0, y, half, height);
          if (!alone) {
            positions[StripElement.solo] = Rect.fromLTWH(
              row.width - half,
              y,
              half,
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
      final over = nameIndex > 0 ? visible[nameIndex - 1] : null;
      final artworkLift = faces.containsKey(over) && !joined.contains(over)
          ? ((heights[over]! - faces[over]!) / 4).clamp(
              0.0,
              AppDesign.spaceXs,
            )
          : 0.0;
      Widget part(bool Function(int) has, Widget Function() build) =>
          isMaster || personal || chIndex == null || !has(chIndex)
          ? const SizedBox.shrink()
          : build();
      // Not on what a hand rests on: levels, pan, Mute and Solo.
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
              child: ExcludeFocus(excluding: personal, child: ExcludeSemantics(
                excluding: personal,
                child: MixerProcessingCell(
                  channel: ch,
                  controller: controller,
                  previews: previews,
                  showPhantom: mine.showPhantom,
                  showGainValue: mine.showGainValue,
                  room: previewRoom,
                  roomForGainValue: widget.alone
                      ? mine.showGainValue
                      : layout.showGainValue,
                  besideHeight: isMaster
                      ? heights[StripElement.processing]! +
                            (stretches ? start : 0)
                      : null,
                  roomy: roomy,
                  onOpen: _openProcessing,
                ),
              )),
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
                    has(StripElement.processing) &&
                    controller.hasProcessor(ch, meterLane!)
                ? () => _openProcessing(
                    widget.alone && previews.length < own.previews.length ||
                            !previews.contains(
                              meterLane == ChannelTab.comp
                                  ? StripPreview.comp
                                  : StripPreview.gate,
                            ) ||
                            MixerProcessingRack.isCompact(
                              previewRoom,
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
              (send) =>
                  shownSends.contains(send.key) &&
                  controller.store.stripHasSend(index, send.key),
            ),
            () => StripSendsCell(
              channel: ch,
              store: controller.store,
              sends: sends,
              shown: shownSends,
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
                        showMeter: mine.showMeter,
                        showScale: mine.showScale,
                        markPhantom:
                            !visible.contains(StripElement.processing) ||
                            !mine.shows(StripElement.processing) ||
                            !previews.contains(StripPreview.gain) ||
                            !mine.showPhantom,
                      )
              : MixerFaderCell(
            personalMixValid: widget.personalMixValid,
            channel: ch,
            controller: controller,
            ready: ready,
            compact: compact,
            showMeter: mine.showMeter,
            showScale: mine.showScale,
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
            members: personal ? const [] : controller.linkedMembers(ch),
            showArtwork:
                layout.showArtwork && mine.showArtwork && ch.showsArtwork,
            showNumber: mine.showNumber,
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
            onMembers: members,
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
      void menu(BuildContext anchor, Offset at, Offset local) {
        final ch = channel;
        controller.select(ch);
        final plate = positions[StripElement.nameplate];
        final rename = _nameplateRename(isMaster, ch.channel);
        final row = positions.entries
            .where(
              (entry) => has(entry.key) && entry.value.contains(local),
            )
            .firstOrNull
            ?.key;
        unawaited(
          showStripMenu(
            anchor,
            controller,
            ch,
            at: at,
            identityChannel: identityChannel ?? ch.channel,
            gain: widget.gain,
            // Beside its page the channel is open.
            onOpen: isMaster || widget.alone ? null : onOpen,
            onMembers: members,
            onMixes: isMaster ? onOpenAt : null,
            onSettings: rename == null
                ? null
                : (anchor) => rename(
                    anchor,
                    plate == null
                        ? local & Size.zero
                        : Rect.fromLTRB(
                            plate.left,
                            plate.bottom - nameHeight,
                            plate.right,
                            plate.bottom,
                          ),
                    icons: false,
                  ),
            onChoose: isMaster || widget.alone
                ? null
                : () => controller.choice.start(ch.key),
            onEdit: widget.alone || !controller.canHoldToEdit
                ? null
                : () => controller.edit.beginAtRow(
                    ch,
                    row ?? StripElement.nameplate,
                  ),
          ),
        );
      }

      final shown = personal || edit != null
          ? content
          : ConsoleMenuArea(onMenu: menu, child: content);
      // How far a strip is scrolled must not share a place with how far the
      // list of strips is.
      final scrollKey = PageStorageKey(('strip', ch.key));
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
                key: scrollKey,
                child: SizedBox(height: contentHeight, child: locked),
              )
            : locked;
      }
      return contentHeight > box.maxHeight
          ? SingleChildScrollView(
              key: scrollKey,
              child: SizedBox(height: contentHeight, child: shown),
            )
          : shown;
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
          onAllNames: widget.onAllNames,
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
          'This output has no name or color here.',
        );
      }
    };
  }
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
    Timings.painted('strip');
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
