import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

import 'package:flutter/services.dart';

import 'controller.dart';
import 'design.dart';
import 'geometry.dart';
import '../settings/prefs.dart';
import 'components/banks.dart';
import 'components/layers.dart';
import 'components/nameplate.dart';
import 'components/rail.dart';
import 'components/midi_sheet.dart';
import 'components/monitor_group.dart';
import 'components/musician_surface.dart';
import 'components/strip.dart';
import 'components/toolbar.dart';

/// Responsive composition only. Shared controls are in components/ and all
/// selection, paging, demo initialisation and writes are in MixerController.
class MixerPage extends StatefulWidget {
  final MixerController controller;
  final ValueChanged<MixerDestination> onNavigate;

  /// Return to the Mixer workspace home.
  final VoidCallback? onHome;
  final bool embedded;
  final bool personalMix;
  final bool Function()? personalMixValid;
  final bool openLayersOnStart;
  const MixerPage({
    super.key,
    required this.controller,
    required this.onNavigate,
    this.onHome,
    this.embedded = false,
    this.personalMix = false,
    this.personalMixValid,
    this.openLayersOnStart = false,
  });
  @override
  State<MixerPage> createState() => _MixerPageState();
}

class _MixerPageState extends State<MixerPage> {
  late final ScrollController _scroll;
  final _focus = FocusNode(debugLabel: 'Mixer keyboard');
  int? _configuredSize;
  String? _bank;
  String? _layerId;
  String? _spillId;
  double? _beforeSpillOffset;
  int? _page;
  late int _followRevision;
  (LogicalKeyboardKey, bool, Object)? _levelPress;

  /// Explicit mixer layout mode. It only appears for app-owned layers and
  /// custom views; All and native banks stay read-only. The draft keys are
  /// local until Save & use, so Cancel never changes the saved layout.
  List<String>? _draftKeys;
  List<MixerChannel>? _draftChannels;
  String? _editSelectionKey;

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
    // The first frame is a return to the retained bank/page, not a change
    // of bank/page that should reset its saved horizontal position.
    _bank = widget.controller.store.bank;
    _layerId = widget.controller.activeLayer.id;
    _spillId = widget.controller.spill?.group.id;
    _page = widget.controller.page;
    _followRevision = widget.controller.followRevision;
    if (widget.openLayersOnStart && !widget.personalMix) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        final controller = widget.controller;
        showMixerLayers(
          context,
          controller,
          onEditLayout: () {
            if (mounted) _startLayoutEdit(controller);
          },
        );
      });
    }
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

  void _startLayoutEdit(MixerController controller) {
    if (widget.personalMix || !controller.canEditLayout) return;
    setState(() {
      _setDraft(controller.editableChannelKeys);
      _editSelectionKey = controller.selectionKey;
    });
  }

  void _setDraft(List<String> keys) {
    _draftKeys = keys;
    _draftChannels = widget.controller.channelsForKeys(keys);
  }

  void _cancelLayoutEdit() {
    setState(() {
      _draftKeys = null;
      _draftChannels = null;
      _editSelectionKey = null;
    });
  }

  Future<void> _saveLayoutEdit(MixerController controller) async {
    final keys = _draftKeys;
    if (keys == null) return;
    await controller.saveEditableChannelKeys(keys);
    if (mounted) _cancelLayoutEdit();
  }

  void _addDraftChannel(String key) {
    if (_draftKeys?.contains(key) ?? false) return;
    setState(() => _setDraft([...?_draftKeys, key]));
  }

  void _removeDraftChannel(String key) {
    if (!(_draftKeys?.contains(key) ?? false)) return;
    setState(() => _setDraft([...?_draftKeys]..remove(key)));
  }

  void _moveDraftChannel(String key, int delta) {
    final visible = _draftChannels?.map((channel) => channel.key).toList();
    final keys = _draftKeys;
    if (visible == null || keys == null) return;
    final from = visible.indexOf(key);
    if (from < 0) return;
    final to = (from + delta).clamp(0, visible.length - 1);
    if (to == from) return;
    visible.insert(to, visible.removeAt(from));
    setState(
        () => _setDraft(widget.controller.mergeVisibleOrder(keys, visible)));
  }

  void _reorderDraftChannel(int oldIndex, int newIndex) {
    final visible = _draftChannels?.map((channel) => channel.key).toList();
    final keys = _draftKeys;
    if (visible == null || keys == null) return;
    if (oldIndex < 0 || oldIndex >= visible.length) return;
    final moved = visible.removeAt(oldIndex);
    visible.insert(newIndex.clamp(0, visible.length), moved);
    setState(
        () => _setDraft(widget.controller.mergeVisibleOrder(keys, visible)));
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
    final level = key == LogicalKeyboardKey.arrowUp ||
        key == LogicalKeyboardKey.arrowDown;
    final move = key == LogicalKeyboardKey.arrowLeft ||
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
                ?.findAncestorWidgetOfExactType<EditableText>() != null) {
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
      _stripInView(strips.indexWhere((s) => s.key == selected), width,
          reveal: true);
      return KeyEventResult.handled;
    }
    final ch = controller.selected;
    if (ch == null || !ch.selected || ch.master != masterSelected) {
      _levelPress = null;
      return KeyEventResult.handled;
    }
    if (!ch.master && !fixed.contains(ch.key)) {
      final index = strips.indexWhere((s) =>
          s.selected && s.key == ch.key && s.channel == ch.channel);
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
              final pageSize = controller.store.strips.length.clamp(16, 9999);
              if (!widget.personalMix && _configuredSize != pageSize) {
                _configuredSize = pageSize;
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted && _configuredSize == pageSize) {
                    controller.configurePageSize(pageSize);
                  }
                });
              }
              final spillId = controller.spill?.group.id;
              final layoutChanged =
                  _bank != controller.store.bank ||
                  _layerId != controller.activeLayer.id;
              if (layoutChanged ||
                  _spillId != spillId ||
                  _page != controller.page) {
                if (_spillId == null && spillId != null) {
                  _beforeSpillOffset = _scroll.hasClients ? _scroll.offset : 0;
                }
                // Ending a spill returns to the strips the operator left.
                final restore =
                    !layoutChanged && _spillId != null && spillId == null
                    ? _beforeSpillOffset ?? 0.0
                    : 0.0;
                _spillId = spillId;
                _bank = controller.store.bank;
                _layerId = controller.activeLayer.id;
                _page = controller.page;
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
              final selectionKey = controller.selectionKey;
              final editing =
                  _draftKeys != null &&
                  controller.canEditLayout &&
                  _editSelectionKey == selectionKey;
              if (_draftKeys != null && !editing) {
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted && _draftKeys != null) _cancelLayoutEdit();
                });
              }
              final pageChannels = widget.personalMix
                  ? controller.personalChannels
                  : editing
                  ? (_draftChannels ?? const <MixerChannel>[])
                  : controller.channels;
              final railWidth = sideRail
                  ? MixerGeometry.mixerRailWidth(constraints.maxWidth)
                  : 0.0;
              final layout = PrefsService.instance.surface(
                controller.mixerScope,
              );
              final autoWidth = MixerGeometry.stripWidth(
                constraints.maxWidth,
                mobile,
                !widget.personalMix && controller.isCustomLayerActive
                    ? controller.effectivePageSize
                    : 8,
                railWidth,
              );
              final usable = constraints.maxWidth - railWidth;
              // Fit whole strips beside the fixed master on phones. Preserve
              // the operator's explicit width and custom layer density.
              final phone =
                  MediaQuery.sizeOf(context).shortestSide <
                  AppDesign.narrowBreakpoint;
              final fittedWidth =
                  phone &&
                      (widget.personalMix || !controller.isCustomLayerActive)
                  ? usable /
                        (usable / MixerGeometry.maxStripWidth).ceil().clamp(
                          2,
                          999,
                        )
                  : autoWidth;
              final stripWidth =
                  (layout.width == 0 ? fittedWidth : layout.width.toDouble())
                      .clamp(
                        AppDesign.touchTarget + 2 * AppDesign.spaceXs,
                        math.max(
                          AppDesign.touchTarget + 2 * AppDesign.spaceXs,
                          usable / 2,
                        ),
                      )
                      .toDouble();
              // Reserve a scrollable channel and the master before pinning.
              // Extra pins follow normal paging when this window is narrow.
              final pinCount = math.max(0, (usable / stripWidth).floor() - 2);
              final pinned = editing || pinCount == 0 || layout.pins.isEmpty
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
              // Edit mode carries a drag handle, the strip name and the
              // options control. Two touch targets plus an inset hold all
              // three; a third target only consumed width on short windows.
              // The list still scrolls horizontally.
              final editingStripWidth = math.max(
                stripWidth,
                MixerStripMetrics.editStripMinWidth,
              );
              Widget strip(MixerChannel ch) => ch.unavailable != null
                  ? UnavailableStrip(key: ValueKey(ch.key), channel: ch)
                  : MixerStrip(
                key: ValueKey(ch.key),
                channel: ch,
                controller: controller,
                personalMixValid: widget.personalMix
                    ? widget.personalMixValid
                    : null,
                identityChannel: ch.master
                    ? controller.masterIdentityChannel
                    : null,
                compact: mobile,
                onControlFocus: (control) => controller.focusReadout(ch, control),
                onOpenProcessing: !widget.personalMix
                    ? (tab) {
                        controller.select(ch);
                        if (!ch.master) {
                          controller.store.setTab(tab);
                        } else if (!controller.openMasterProcessing(tab)) {
                          return controller.masterProcessingUnavailableReason;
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
              // Layout edit header: the drag handle lives here, not over
              // the fader, so normal mixing gestures stay untouched. The
              // menu is a tap alternative for moving or removing a strip.
              Widget editHeader(MixerChannel ch, int index) {
                final palette = ConsolePalette.of(context);
                return Container(
                  height: AppDesign.touchTarget,
                  color: palette.chip,
                  child: Row(
                    children: [
                      Expanded(
                        child: ReorderableDragStartListener(
                          index: index,
                          child: Row(
                            children: [
                              const SizedBox(width: 4),
                              Semantics(
                                label: 'Reorder ${ch.name}',
                                child: Icon(
                                  Icons.drag_indicator,
                                  size: 18,
                                  color: palette.mutedText,
                                ),
                              ),
                              const SizedBox(width: 4),
                              Expanded(
                                child: Text(
                                  ch.name,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: mixerType(
                                    context,
                                    12,
                                    weight: FontWeight.w600,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                      PopupMenuButton<String>(
                        popUpAnimationStyle: AnimationStyle.noAnimation,
                        tooltip: 'Strip options',
                        icon: Icon(Icons.more_horiz, color: palette.mutedText),
                        color: palette.chip,
                        onSelected: (value) {
                          switch (value) {
                            case 'left':
                              _moveDraftChannel(ch.key, -1);
                            case 'right':
                              _moveDraftChannel(ch.key, 1);
                            case 'remove':
                              _removeDraftChannel(ch.key);
                          }
                        },
                        itemBuilder: (context) => [
                          PopupMenuItem(
                            value: 'left',
                            enabled: index > 0,
                            child: const Text('Move left'),
                          ),
                          PopupMenuItem(
                            value: 'right',
                            enabled: index < channels.length - 1,
                            child: const Text('Move right'),
                          ),
                          const PopupMenuItem(
                            value: 'remove',
                            child: Text('Remove'),
                          ),
                        ],
                      ),
                    ],
                  ),
                );
              }

              Widget addStripTile() {
                final palette = ConsolePalette.of(context);
                return Builder(
                  builder: (anchor) => Material(
                    color: palette.panel,
                    child: InkWell(
                      onTap: () {
                        // This tile fills the strip column, so it is
                        // a full-height drop target while the label
                        // sits in the middle. Anchor the chooser to
                        // the tile's top edge: a full-height anchor
                        // leaves only the space above it, which is
                        // the bar rather than the strip area.
                        final box = anchor.findRenderObject() as RenderBox?;
                        showMixerLayerAddPanel(
                          anchor,
                          controller,
                          included: () => _draftKeys ?? const <String>[],
                          onAdd: _addDraftChannel,
                          anchorBounds: box != null && box.hasSize
                              ? Rect.fromLTWH(
                                  0,
                                  0,
                                  box.size.width,
                                  math.min(
                                    box.size.height,
                                    AppDesign.touchTarget,
                                  ),
                                )
                              : null,
                        );
                      },
                      child: Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.add_circle_outline,
                              size: 30,
                              color: palette.accent,
                            ),
                            const SizedBox(height: 6),
                            Text(
                              'Add strip',
                              style: mixerType(
                                context,
                                12,
                                color: palette.mutedText,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                );
              }

              Widget editableStripList() => LayoutBuilder(
                builder: (context, box) {
                  final itemHeight = box.maxHeight;
                  return ReorderableListView.builder(
                    scrollDirection: Axis.horizontal,
                    scrollController: _scroll,
                    buildDefaultDragHandles: false,
                    itemExtent: editingStripWidth,
                    itemCount: channels.length + 1,
                    onReorderItem: _reorderDraftChannel,
                    itemBuilder: (context, index) {
                      if (index == channels.length) {
                        return SizedBox(
                          key: const ValueKey('mixer-edit-add'),
                          width: editingStripWidth,
                          height: itemHeight,
                          child: addStripTile(),
                        );
                      }
                      final ch = channels[index];
                      // The strip positions every row itself, so it
                      // needs the full item width: a loose cross axis
                      // lets the body collapse to zero width.
                      return SizedBox(
                        key: ValueKey('mixer-edit:${ch.key}'),
                        width: editingStripWidth,
                        height: itemHeight,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            editHeader(ch, index),
                            SizedBox(
                              height: (itemHeight - AppDesign.touchTarget)
                                  .clamp(0.0, itemHeight),
                              child: strip(ch),
                            ),
                          ],
                        ),
                      );
                    },
                  );
                },
              );
              Widget emptyState() {
                if (widget.personalMix) {
                  return const ConsoleStatus(label: 'No sources for this mix');
                }
                final view = controller.activeCustomView;
                if (controller.isCustomLayerActive || view != null) {
                  return ConsoleStatus(
                    label: controller.layerEmptyMessage,
                    icon: Icons.layers_outlined,
                    action: ConsoleButton(
                      label: controller.isCustomLayerActive
                          ? 'Edit layer'
                          : 'Edit view',
                      onPressed: () => showMixerLayers(
                        context,
                        controller,
                        editActive: true,
                      ),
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
                width: railWidth,
                child: MixerRail(controller: controller),
              );

              return Focus(
                focusNode: _focus,
                autofocus: true,
                onFocusChange: (focused) {
                  if (!focused) _levelPress = null;
                },
                onKeyEvent: widget.personalMix || arrangement != null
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
                      if (editing)
                        _MixerEditBar(
                          onCancel: _cancelLayoutEdit,
                          onSave: () => _saveLayoutEdit(controller),
                        )
                      else if (!widget.personalMix && controller.spill != null)
                        MonitorSpillBar(controller, controller.spill!)
                      else if (arrangement != null)
                        _ArrangementBar(controller: controller),
                      Expanded(
                        child: arrangement != null && !editing
                            ? MusicianSurfaceView(
                                key: ObjectKey(arrangement),
                                controller: controller,
                                layout: arrangement,
                              )
                            : !widget.personalMix &&
                                pageChannels.isEmpty &&
                                pinned.isEmpty &&
                                !editing
                            ? emptyState()
                            : Row(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  if (sideRail && layout.railLeft) rail(),
                                  if (layout.masterLeft) master(),
                                  for (final ch in pinned)
                                    SizedBox(
                                      key: ValueKey('pin:${ch.key}'),
                                      width: stripWidth,
                                      child: strip(ch),
                                    ),
                                  Expanded(
                                    child:
                                        channels.isEmpty &&
                                            pinned.isEmpty &&
                                            !editing
                                        ? emptyState()
                                        : editing
                                        ? editableStripList()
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
                                            child: ValueListenableBuilder<bool>(
                                              valueListenable:
                                                  controller.faderTouchActive,
                                              builder: (context, held, _) =>
                                                  ListView.builder(
                                                    // Keeps its place while the
                                                    // mixer reconnects.
                                                    key: PageStorageKey((
                                                      'mixer-strips',
                                                      widget.personalMix,
                                                    )),
                                                    physics: held
                                                        ? const NeverScrollableScrollPhysics()
                                                        : null,
                                                    controller: _scroll,
                                                    scrollDirection:
                                                        Axis.horizontal,
                                                    itemExtent: stripWidth,
                                                    itemCount: channels.length,
                                                    itemBuilder: (context, i) =>
                                                        strip(channels[i]),
                                                  ),
                                            ),
                                          ),
                                  ),
                                  if (!layout.masterLeft) master(),
                                  if (sideRail && !layout.railLeft) rail(),
                                ],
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
        height: MixerLayerMetrics.barHeight,
        padding: MixerLayerMetrics.barPadding,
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
            const SizedBox(width: MixerLayerMetrics.gap),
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
                style: mixerType(context, AppDesign.caption, color: palette.bus),
              ),
            ),
            MidiSurfaceButton(controller),
          ],
        ),
      ),
    );
  }
}

/// Actions for the temporary layout draft.
class _MixerEditBar extends StatelessWidget {
  final VoidCallback onCancel;
  final VoidCallback onSave;

  const _MixerEditBar({required this.onCancel, required this.onSave});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Material(
      color: palette.panel,
      child: Container(
        height: MixerLayerMetrics.barHeight,
        padding: MixerLayerMetrics.barPadding,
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
            const SizedBox(width: MixerLayerMetrics.gap),
            const Expanded(
              child: ConsoleText(
                'Edit layout',
                role: ConsoleTextRole.body,
                weight: FontWeight.w600,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            ConsoleButton(
              label: 'Cancel',
              variant: ConsoleButtonVariant.quiet,
              size: ConsoleButtonSize.dense,
              onPressed: onCancel,
            ),
            const SizedBox(width: MixerLayerMetrics.gap),
            ConsoleButton(
              label: 'Save & use',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.dense,
              onPressed: onSave,
            ),
          ],
        ),
      ),
    );
  }
}
