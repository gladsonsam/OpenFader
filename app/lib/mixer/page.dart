import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

import 'package:flutter/services.dart';

import 'controller.dart';
import 'design.dart';
import 'geometry.dart';
import 'mixer_layers.dart';
import 'surface_layout.dart';
import '../settings/prefs.dart';
import 'components/banks.dart';
import 'components/layout_panel.dart';
import 'components/nameplate.dart';
import 'components/rail.dart';
import 'components/midi_sheet.dart';
import 'components/monitor_group.dart';
import 'components/musician_surface.dart';
import 'components/strip.dart';
import 'components/strip_edit.dart';
import 'components/toolbar.dart';

/// Responsive composition only. Shared controls are in components/ and all
/// selection, demo initialisation and writes are in MixerController.
class MixerPage extends StatefulWidget {
  final MixerController controller;
  final ValueChanged<MixerDestination> onNavigate;

  /// Return to the Mixer workspace home.
  final VoidCallback? onHome;
  final bool embedded;
  final bool personalMix;
  final bool Function()? personalMixValid;
  const MixerPage({
    super.key,
    required this.controller,
    required this.onNavigate,
    this.onHome,
    this.embedded = false,
    this.personalMix = false,
    this.personalMixValid,
  });
  @override
  State<MixerPage> createState() => _MixerPageState();
}

class _MixerPageState extends State<MixerPage> {
  late final ScrollController _scroll;
  final _focus = FocusNode(debugLabel: 'Mixer keyboard');
  String? _shownPage;
  String? _spillId;
  double? _beforeSpillOffset;
  late int _followRevision;
  (LogicalKeyboardKey, bool, Object)? _levelPress;

  /// Width while a strip edge is dragged, with the part of a point the saved
  /// width leaves out.
  double? _dragWidth;

  @override
  void initState() {
    super.initState();
    // Retain horizontal scroll across tab switches (channel home returns
    // to the same mixer state).
    _scroll = ScrollController(
      initialScrollOffset: widget.personalMix
          ? 0
          : widget.controller.scrollOffset,
      onAttach: (_) {
        if (!widget.personalMix) widget.controller.stripGridAttached(true);
      },
      onDetach: (_) {
        if (!widget.personalMix) widget.controller.stripGridAttached(false);
      },
    );
    // The first frame is a return to the page left before, not a change of
    // page that should reset its horizontal position.
    _shownPage = widget.controller.selectionKey;
    _spillId = widget.controller.spill?.group.id;
    _followRevision = widget.controller.followRevision;
  }

  @override
  void dispose() {
    if (!widget.personalMix) {
      widget.controller.scrollOffset = _scroll.hasClients ? _scroll.offset : 0;
    }
    _scroll.dispose();
    _focus.dispose();
    super.dispose();
  }

  /// The edge follows the pointer: the strips before it take the same change
  /// in width, so the list scrolls by as much.
  void _dragStrip(double dx, int? index, double width, double most) {
    final from = _dragWidth ?? width;
    final next = (from + dx).clamp(SurfaceLayout.minWidth.toDouble(), most);
    final change = next.round() - from.round();
    _dragWidth = next.toDouble();
    if (change == 0) return;
    final position = _scroll.positions.singleOrNull;
    if (index != null && position != null && position.maxScrollExtent > 0) {
      position.correctPixels(math.max(0, position.pixels + index * change));
    }
    widget.controller.edit.setWidth(next.round(), merge: 'width');
  }

  void _endDragStrip() {
    _dragWidth = null;
    widget.controller.edit.endStep();
  }

  KeyEventResult _editShortcut(KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (event is! KeyDownEvent ||
        !(keyboard.isControlPressed || keyboard.isMetaPressed)) {
      return KeyEventResult.ignored;
    }
    final edit = widget.controller.edit;
    if (event.logicalKey == LogicalKeyboardKey.keyY ||
        event.logicalKey == LogicalKeyboardKey.keyZ &&
            keyboard.isShiftPressed) {
      edit.redo();
    } else if (event.logicalKey == LogicalKeyboardKey.keyZ) {
      edit.undo();
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  ScrollPosition? get _idleViewport {
    final position = _scroll.positions.singleOrNull;
    if (position == null ||
        !position.hasContentDimensions ||
        !position.hasViewportDimension ||
        !position.hasPixels ||
        position.isScrollingNotifier.value) {
      return null;
    }
    return position;
  }

  // Item offsets run from the leading edge of the list in either direction.
  // Only navigation can scroll the surface. A shortcut that changes audio
  // needs the selected strip to be in view already.
  bool _stripInView(int index, double width, {bool reveal = false}) {
    final position = _idleViewport;
    if (position == null || index < 0) return false;
    final left = width * index;
    final right = left + width;
    final offset = left < position.pixels
        ? left
        : right > position.pixels + position.viewportDimension
        ? right - position.viewportDimension
        : position.pixels;
    if ((offset - position.pixels).abs() < 0.01) return true;
    if (reveal) {
      _scroll.jumpTo(offset.clamp(0.0, position.maxScrollExtent).toDouble());
    }
    return false;
  }

  KeyEventResult _shortcut(
    KeyEvent event,
    Object layer,
    List<MixerChannel> strips,
    Set<String> fixed,
    double width,
    bool masterSelected,
  ) {
    final keyboard = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final fine = keyboard.isShiftPressed;
    final level =
        key == LogicalKeyboardKey.arrowUp ||
        key == LogicalKeyboardKey.arrowDown;
    final move =
        key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.arrowRight;
    final toggle =
        key == LogicalKeyboardKey.keyM || key == LogicalKeyboardKey.keyS;
    if (event is! KeyRepeatEvent) _levelPress = null;
    if (!(level || move || toggle) ||
        event is KeyUpEvent ||
        event.synthesized ||
        keyboard.isAltPressed ||
        keyboard.isControlPressed ||
        keyboard.isMetaPressed ||
        fine && !level ||
        FocusManager.instance.primaryFocus?.context
                ?.findAncestorWidgetOfExactType<EditableText>() !=
            null) {
      return KeyEventResult.ignored;
    }
    final controller = widget.controller;
    if (!controller.onStripLayer(layer)) {
      _levelPress = null;
      return KeyEventResult.handled;
    }
    if (move) {
      if (_idleViewport == null) return KeyEventResult.handled;
      controller.moveSelection(key == LogicalKeyboardKey.arrowLeft ? -1 : 1);
      final selected = controller.selected?.key;
      _stripInView(
        strips.indexWhere((s) => s.key == selected),
        width,
        reveal: true,
      );
      return KeyEventResult.handled;
    }
    final ch = controller.selected;
    if (ch == null || !ch.selected || ch.master != masterSelected) {
      _levelPress = null;
      return KeyEventResult.handled;
    }
    if (!ch.master && !fixed.contains(ch.key)) {
      final index = strips.indexWhere(
        (s) => s.selected && s.key == ch.key && s.channel == ch.channel,
      );
      if (!_stripInView(index, width)) {
        _levelPress = null;
        return KeyEventResult.handled;
      }
    }
    if (level) {
      // A held arrow must not follow solo or cross a change of mix.
      final scope = controller.faderScope(ch);
      final press = scope == null ? null : (key, fine, scope);
      if (event is KeyDownEvent) _levelPress = press;
      if (press == null || _levelPress != press) {
        _levelPress = null;
        return KeyEventResult.handled;
      }
      final up = key == LogicalKeyboardKey.arrowUp;
      if (fine) {
        controller.nudgeFineSelected(up);
      } else {
        controller.nudgeSelected(up ? .01 : -.01);
      }
    } else if (event is KeyDownEvent) {
      if (key == LogicalKeyboardKey.keyM) {
        controller.toggleMute(ch);
      } else {
        mixerSoloAction(context, controller, ch);
      }
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Material(
    color: ConsolePalette.of(context).background,
    child: SafeArea(
      bottom: false,
      child: LayoutBuilder(
        builder: (context, constraints) {
          final controller = widget.controller;
          final mobile = constraints.maxWidth < AppDesign.narrowBreakpoint;
          final sideRail = !mobile && !widget.personalMix;
          return ListenableBuilder(
            // Rebuild on prefs too so large-targets/interface changes
            // apply without reopening the screen (rare notifications).
            listenable: Listenable.merge([controller, PrefsService.instance]),
            builder: (context, _) {
              if (widget.personalMix &&
                  widget.personalMixValid?.call() != true) {
                return const ConsoleStatus(label: 'Monitor mix unavailable');
              }
              final spillId = controller.spill?.group.id;
              final shownPage = controller.selectionKey;
              final layoutChanged = _shownPage != shownPage;
              if (layoutChanged || _spillId != spillId) {
                if (_spillId == null && spillId != null) {
                  _beforeSpillOffset = _scroll.hasClients ? _scroll.offset : 0;
                }
                // Ending a spill returns to the strips the operator left.
                final restore =
                    !layoutChanged && _spillId != null && spillId == null
                    ? _beforeSpillOffset ?? 0.0
                    : 0.0;
                _spillId = spillId;
                _shownPage = shownPage;
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted && _scroll.hasClients && _spillId == spillId) {
                    _scroll.jumpTo(
                      restore
                          .clamp(0.0, _scroll.position.maxScrollExtent)
                          .toDouble(),
                    );
                  }
                });
              }
              final layer = controller.stripLayer;
              final arrangement = widget.personalMix
                  ? null
                  : controller.musicianLayout;
              final editing = !widget.personalMix && controller.edit.active;
              final pageChannels = widget.personalMix
                  ? controller.personalChannels
                  : controller.channels;
              final railWidth = sideRail
                  ? MixerGeometry.mixerRailWidth(constraints.maxWidth)
                  : 0.0;
              final layout = controller.surface;
              final page = controller.activeLayer;
              final density = widget.personalMix
                  ? MixerLayer.defaultStripsPerPage
                  : page.stripsPerPage;
              final autoWidth = MixerGeometry.stripWidth(
                constraints.maxWidth,
                mobile,
                density,
                railWidth,
              );
              final usable = constraints.maxWidth - railWidth;
              // Fit whole strips beside the fixed master on phones. Preserve
              // the operator's explicit width and a density saved with the page.
              final phone =
                  MediaQuery.sizeOf(context).shortestSide <
                  AppDesign.narrowBreakpoint;
              final fittedWidth =
                  phone && density == MixerLayer.defaultStripsPerPage
                  ? usable /
                        (usable / MixerGeometry.maxStripWidth).ceil().clamp(
                          2,
                          999,
                        )
                  : autoWidth;
              final ownWidth = !widget.personalMix && page.width != 0
                  ? page.width
                  : layout.width;
              final minWidth = SurfaceLayout.minWidth.toDouble();
              final maxWidth = math.max(minWidth, usable / 2);
              final stripWidth =
                  (ownWidth == 0 ? fittedWidth : ownWidth.toDouble())
                      .clamp(minWidth, maxWidth)
                      .toDouble();
              // The edit panel takes the place of the sidebar. A narrow
              // window has it over the lower part of the strips instead.
              // Strip sizes stay as they are without it.
              final sidePanel =
                  editing &&
                  constraints.maxWidth >= AppDesign.compactToolbarBreakpoint;
              final sideWidth = !editing
                  ? railWidth
                  : sidePanel
                  ? LayoutPanelMetrics.width
                  : 0.0;
              // Reserve a scrollable channel and the master before pinning.
              // Extra pins stay in the list when this window is narrow.
              final pinCount = math.max(
                0,
                ((constraints.maxWidth - sideWidth) / stripWidth).floor() - 2,
              );
              final pinned = pinCount == 0 || layout.pins.isEmpty
                  ? const <MixerChannel>[]
                  : widget.personalMix
                  ? [
                      for (final key in layout.pins)
                        for (final channel in pageChannels)
                          if (channel.key == key) channel,
                    ].take(pinCount).toList()
                  : controller
                        .pinnedChannels(layout.pins)
                        .take(pinCount)
                        .toList();
              final keys = pinned.map((c) => c.key).toSet();
              final channels = pinned.isEmpty
                  ? pageChannels
                  : pageChannels.where((c) => !keys.contains(c.key)).toList();
              if (!widget.personalMix &&
                  _followRevision != controller.followRevision) {
                final revision = _followRevision = controller.followRevision;
                final index = channels.indexWhere((ch) => ch.selected);
                if (index >= 0) {
                  final key = channels[index].key;
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (!mounted ||
                        !_scroll.hasClients ||
                        controller.followRevision != revision ||
                        controller.selected?.key != key) {
                      return;
                    }
                    _stripInView(index, stripWidth, reveal: true);
                  });
                }
              }
              final order = [for (final ch in channels) ch.key];
              Widget strip(MixerChannel ch, {int? index}) =>
                  ch.unavailable != null
                  ? UnavailableStrip(key: ValueKey(ch.key), channel: ch)
                  : MixerStrip(
                      key: ValueKey(ch.key),
                      channel: ch,
                      controller: controller,
                      overlay: !editing
                          ? null
                          : (rows) => StripEditOverlay(
                              controller: controller,
                              channel: ch,
                              rows: rows,
                              index: index,
                              order: order,
                              onWidth: ch.master
                                  ? null
                                  : (dx) => _dragStrip(
                                      dx,
                                      index,
                                      stripWidth,
                                      maxWidth,
                                    ),
                              onWidthEnd: _endDragStrip,
                            ),
                      personalMixValid: widget.personalMix
                          ? widget.personalMixValid
                          : null,
                      identityChannel: ch.master
                          ? controller.masterIdentityChannel
                          : null,
                      compact: mobile,
                      onControlFocus: (control) =>
                          controller.focusReadout(ch, control),
                      onOpenProcessing: !widget.personalMix
                          ? (tab) {
                              controller.select(ch);
                              if (!ch.master) {
                                controller.store.setTab(tab);
                              } else if (!controller.openMasterProcessing(
                                tab,
                              )) {
                                return controller
                                    .masterProcessingUnavailableReason;
                              }
                              widget.onNavigate(MixerDestination.channel);
                              return null;
                            }
                          : null,
                      onOpenAt: !widget.personalMix && ch.master
                          ? (anchor) => showMixerBuses(anchor, controller)
                          : null,
                      onOpen: () {
                        if (widget.personalMix) return;
                        controller.select(ch);
                        if (ch.master) {
                          showMixerBuses(context, controller);
                        } else {
                          widget.onNavigate(MixerDestination.channel);
                        }
                      },
                    );
              Widget editableStrips() => ReorderableListView.builder(
                scrollDirection: Axis.horizontal,
                scrollController: _scroll,
                buildDefaultDragHandles: false,
                itemExtent: stripWidth,
                itemCount: channels.length,
                onReorderItem: (from, to) =>
                    controller.edit.moveChannel(order, from, to),
                itemBuilder: (context, index) => KeyedSubtree(
                  key: ValueKey(('edit', order[index])),
                  child: strip(channels[index], index: index),
                ),
              );
              Widget emptyState() {
                if (widget.personalMix) {
                  return const ConsoleStatus(label: 'No sources for this mix');
                }
                if (editing ||
                    controller.isCustomLayerActive ||
                    !page.followsBank) {
                  return ConsoleStatus(
                    label: controller.layerEmptyMessage,
                    icon: Icons.layers_outlined,
                    action: ConsoleButton(
                      label: 'Choose channels',
                      onPressed: () => editing
                          ? controller.edit.open(EditTab.channels)
                          : controller.edit.begin(EditTab.channels),
                    ),
                  );
                }
                final loading = controller.store.bankLoading;
                return ConsoleStatus(
                  label: loading
                      ? 'Loading channels'
                      : controller.store.emptyBankMessage,
                  loading: loading,
                );
              }

              final bottomInset = MediaQuery.paddingOf(context).bottom;
              final output = controller.masterFor(
                personalMix: widget.personalMix,
              );
              Widget master() => SizedBox(
                key: const ValueKey('fixed-master'),
                width: stripWidth,
                child: strip(output),
              );
              Widget rail() => SizedBox(
                key: const ValueKey('mixer-sidebar'),
                width: sideWidth,
                child: editing
                    ? LayoutPanel(controller: controller)
                    : MixerRail(controller: controller),
              );
              final showSide = editing ? sidePanel : sideRail;

              Widget withPanel(Widget strips) => !editing || sidePanel
                  ? strips
                  : LayoutBuilder(
                      builder: (context, box) => Stack(
                        children: [
                          Positioned.fill(
                            bottom: LayoutPanelMetrics.tabsHeight,
                            child: strips,
                          ),
                          Positioned(
                            left: 0,
                            right: 0,
                            bottom: 0,
                            child: LayoutPanel(
                              controller: controller,
                              overlay: true,
                              height:
                                  box.maxHeight * LayoutPanelMetrics.coverage,
                            ),
                          ),
                        ],
                      ),
                    );

              return Focus(
                focusNode: _focus,
                autofocus: true,
                onFocusChange: (focused) {
                  if (!focused) _levelPress = null;
                },
                onKeyEvent: editing
                    ? (_, event) => _editShortcut(event)
                    : widget.personalMix || arrangement != null
                    ? null
                    : (_, event) => _shortcut(
                        event,
                        layer,
                        channels,
                        keys,
                        stripWidth,
                        output.selected,
                      ),
                child: Column(
                  children: [
                    if (!widget.embedded && !widget.personalMix)
                      MixerToolbar(
                        controller: controller,
                        onNavigate: widget.onNavigate,
                        onHome: widget.onHome,
                        compact:
                            constraints.maxWidth <
                            AppDesign.compactToolbarBreakpoint,
                        onOpenTools: widget.onHome,
                      ),
                    if (!widget.personalMix && controller.spill != null)
                      MonitorSpillBar(controller, controller.spill!)
                    else if (arrangement != null && !editing)
                      _ArrangementBar(controller: controller),
                    Expanded(
                      child: withPanel(
                        arrangement != null
                            ? Row(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  if (sidePanel && layout.railLeft) rail(),
                                  Expanded(
                                    child: IgnorePointer(
                                      ignoring: editing,
                                      child: Opacity(
                                        opacity: editing ? .6 : 1,
                                        child: MusicianSurfaceView(
                                          key: ObjectKey(arrangement),
                                          controller: controller,
                                          layout: arrangement,
                                        ),
                                      ),
                                    ),
                                  ),
                                  if (sidePanel && !layout.railLeft) rail(),
                                ],
                              )
                            : !widget.personalMix &&
                                  controller.store.engine.strips.isEmpty &&
                                  !editing
                            ? emptyState()
                            : Row(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  if (showSide && layout.railLeft) rail(),
                                  if (layout.masterLeft) master(),
                                  for (final ch in pinned)
                                    SizedBox(
                                      key: ValueKey('pin:${ch.key}'),
                                      width: stripWidth,
                                      child: strip(ch),
                                    ),
                                  Expanded(
                                    child:
                                        (editing ? pageChannels : channels)
                                                .isEmpty &&
                                            (editing || pinned.isEmpty)
                                        ? emptyState()
                                        : ScrollConfiguration(
                                            behavior:
                                                const MaterialScrollBehavior()
                                                    .copyWith(
                                                      scrollbars: false,
                                                      dragDevices: {
                                                        PointerDeviceKind.touch,
                                                        PointerDeviceKind.mouse,
                                                        PointerDeviceKind
                                                            .trackpad,
                                                      },
                                                    ),
                                            // Keeps its place during an edit
                                            // and while the mixer reconnects.
                                            child: KeyedSubtree(
                                              key: PageStorageKey((
                                                'mixer-strips',
                                                widget.personalMix,
                                              )),
                                              child: editing
                                                  ? editableStrips()
                                                  : ValueListenableBuilder<
                                                      bool
                                                    >(
                                                      valueListenable:
                                                          controller
                                                              .faderTouchActive,
                                                      builder:
                                                          (
                                                            context,
                                                            held,
                                                            _,
                                                          ) => ListView.builder(
                                                            physics: held
                                                                ? const NeverScrollableScrollPhysics()
                                                                : null,
                                                            controller: _scroll,
                                                            scrollDirection:
                                                                Axis.horizontal,
                                                            itemExtent:
                                                                stripWidth,
                                                            itemCount:
                                                                channels.length,
                                                            itemBuilder:
                                                                (
                                                                  context,
                                                                  i,
                                                                ) => strip(
                                                                  channels[i],
                                                                ),
                                                          ),
                                                    ),
                                            ),
                                          ),
                                  ),
                                  if (!layout.masterLeft) master(),
                                  if (showSide && !layout.railLeft) rail(),
                                ],
                              ),
                      ),
                    ),
                    // The system gesture area belongs to the selected mix.
                    // Keep it outside the scrolling channel nameplates.
                    if (bottomInset > 0)
                      SizedBox(
                        width: double.infinity,
                        height: bottomInset,
                        child: ColoredBox(
                          color: mixerTapeColor(
                            ConsolePalette.of(context),
                            output,
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          );
        },
      ),
    ),
  );
}

/// Active arranged layer: names the layer and its mix, with MIDI mapping.
class _ArrangementBar extends StatelessWidget {
  final MixerController controller;
  const _ArrangementBar({required this.controller});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Material(
      color: palette.panel,
      child: Container(
        height: AppDesign.touchTarget + AppDesign.spaceSm,
        padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceLg,
          vertical: AppDesign.spaceXs,
        ),
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: palette.line)),
        ),
        child: Row(
          children: [
            Icon(
              Icons.layers_outlined,
              size: AppDesign.iconSize,
              color: palette.mutedText,
            ),
            const SizedBox(width: AppDesign.spaceSm),
            Expanded(
              child: ConsoleText(
                controller.activeLayer.name,
                weight: FontWeight.w600,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            Flexible(
              child: Text(
                controller.store.masterName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: mixerType(
                  context,
                  AppDesign.caption,
                  color: palette.bus,
                ),
              ),
            ),
            MidiSurfaceButton(controller),
          ],
        ),
      ),
    );
  }
}
