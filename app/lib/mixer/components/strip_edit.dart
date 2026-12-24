import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../ui/console.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../strip_layout.dart';
import 'layout_gestures.dart';
import 'layout_panel.dart' show showPutOnPage;
import 'strip.dart';

/// Edit targets on top of a strip. The strip below takes no input.
class StripEditOverlay extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final MixerChannel channel;

  /// Every visible row, in order from the top.
  final Map<StripElement, StripRow> rows;
  final double room;
  final bool scrolls;

  /// Position in the list. Null for a strip that stays in place.
  final int? index;
  final List<String> order;

  /// Begins a drag of the whole strip, or of its edge.
  final LayoutDrag? Function(Offset at) onLift;
  final LayoutDrag? Function(Offset at) onWidth;

  /// The same in small steps, wider for true.
  final ValueChanged<bool>? onWidthStep;

  /// The main strip beside the panel is sized by its left edge.
  final bool leftEdge;
  const StripEditOverlay({
    super.key,
    required this.controller,
    required this.gestures,
    required this.channel,
    required this.rows,
    required this.room,
    required this.scrolls,
    this.index,
    this.order = const [],
    required this.onLift,
    required this.onWidth,
    this.onWidthStep,
    this.leftEdge = false,
  });

  LayoutEdit get _edit => controller.edit;
  StripKind get _kind => controller.stripKind(channel);

  /// Whether this strip has [row] to touch, not only a place for it.
  bool _has(StripElement row) =>
      controller.layoutOf(channel).shows(row) && _edit.hasRow(channel, row);

  /// Changes start from the strip that was touched. A choice for one type
  /// moves to the type of this strip.
  void _aim() {
    if (_edit.kind != null && _edit.kind != _kind) _edit.target(kind: _kind);
  }

  void _place(StripElement row, StripElement other, {required bool after}) {
    if (row == other) return;
    final order = [...controller.stripLayout(_kind).order]..remove(row);
    order.insert(order.indexOf(other) + (after ? 1 : 0), row);
    _edit.strips((layout) => layout.withOrder(order));
  }

  LayoutDrag? _liftRow(StripElement row, Offset at) {
    _aim();
    final kind = _kind;
    gestures.chosen.value = (kind: kind, row: row);
    final start = {
      for (final entry in rows.entries) entry.key: entry.value.rect,
    };
    final held = start[row]!;
    final others = [...start.keys]..remove(row);
    final from = start.keys.toList().indexOf(row);
    // Without the held row the ones after it close up.
    final next = others.elementAtOrNull(from);
    final closed = next == null ? 0.0 : start[next]!.top - held.top;
    final middles = [
      for (final (index, other) in others.indexed)
        start[other]!.center.dy - (index < from ? 0 : closed),
    ];
    final most = start.values.last.bottom - held.height;
    var place = from;
    void lift(double top) =>
        gestures.row.value = (kind: kind, row: row, top: top);
    lift(held.top);
    return LayoutDrag(
      move: (now) {
        final top = (held.top + (now.dy - at.dy) / gestures.zoom).clamp(
          start.values.first.top,
          most,
        );
        lift(top);
        final to = middles.where((middle) => middle < top).length;
        if (to == place) return;
        place = to;
        _edit.attempt(
          to == from
              ? null
              : () => to > 0
                    ? _place(row, others[to - 1], after: true)
                    : _place(row, others.first, after: false),
        );
      },
    );
  }

  /// The edge of a row that faces the fader moves; the fader gives or takes
  /// the height.
  LayoutDrag? _sizeRow(StripElement row, bool above, Offset at) {
    _aim();
    final (:rect, :least, :automatic, :most) = rows[row]!;
    final layout = controller.stripLayout(_kind);
    final fader = layout.adjustment(StripElement.fader);
    final before = layout.adjustment(row);
    final top = math.min(most, rect.height + room);
    var value = before;
    var snapped = (rect.height - automatic).abs() < AppDesign.spaceXs;
    return LayoutDrag(
      move: (now) {
        final by = (now.dy - at.dy) / gestures.zoom * (above ? 1 : -1);
        final wanted = rect.height + by;
        final height = wanted.clamp(least, math.max(least, top));
        gestures.stopAt(
          (wanted - height).abs() < 1 ? null : (kind: _kind, row: row),
        );
        final span = height < automatic ? automatic - least : most - automatic;
        var share = span <= 0 ? 0.0 : (height - automatic) / span;
        // The automatic height is easy to hit again.
        final snap = (height - automatic).abs() < AppDesign.spaceXs;
        if (snap) share = 0;
        if (snap && !snapped) hapticTick();
        snapped = snap;
        gestures.size.value = snap
            ? 'Automatic'
            : '${(height / automatic * 100).round()} %';
        final next = by.abs() < 1
            ? before
            : ((share + fader) / _sizeStep).round() * _sizeStep;
        if (next == value) return;
        value = next;
        _edit.attempt(
          next == before
              ? null
              : () => _edit.strips((layout) => layout.withSize(row, next)),
        );
      },
    );
  }

  static const _sizeStep = .025;

  /// Stays open, so a row can be moved or sized in a few quick taps.
  Future<void> _tools(BuildContext anchor, StripElement row) async =>
      gestures.dragging
      ? null
      : showAnchoredPopover<void>(
          label: '${row.label} row',
          anchor,
          (context) => ListenableBuilder(
            listenable: controller,
            builder: (context, _) {
              final rows = controller.layoutOf(channel).visibleOrder;
              final index = rows.indexOf(row);
              final size = controller.stripLayout(_kind).adjustment(row);
              void resize(double by) {
                _aim();
                _edit.strips((layout) => layout.withSize(row, size + by));
              }

              Widget tool(String label, IconData icon, VoidCallback? onTap) =>
                  ConsoleIconButton(
                    label: label,
                    onPressed: onTap,
                    child: Icon(icon),
                  );
              return Padding(
                padding: const EdgeInsets.all(AppDesign.spaceXs),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    if (row == StripElement.buttons)
                      tool('Change button', Icons.ads_click, () {
                        Navigator.pop(context);
                        _edit.point(_buttonPlace);
                      }),
                    if (!row.mandatory)
                      tool(
                        'Hide ${row.label}',
                        Icons.visibility_off_outlined,
                        () {
                          _aim();
                          _edit.hideRow(channel, row);
                          Navigator.pop(context);
                        },
                      ),
                    tool(
                      'Move up',
                      Icons.arrow_upward,
                      index > 0
                          ? () {
                              _aim();
                              _place(row, rows[index - 1], after: false);
                            }
                          : null,
                    ),
                    tool(
                      'Move down',
                      Icons.arrow_downward,
                      index >= 0 && index + 1 < rows.length
                          ? () {
                              _aim();
                              _place(row, rows[index + 1], after: true);
                            }
                          : null,
                    ),
                    tool(
                      'Smaller',
                      Icons.unfold_less,
                      size > -1 ? () => resize(-.25) : null,
                    ),
                    tool(
                      'Bigger',
                      Icons.unfold_more,
                      size < 1 ? () => resize(.25) : null,
                    ),
                  ],
                ),
              );
            },
          ),
          width:
              AppDesign.touchTarget * (row == StripElement.buttons ? 6 : 5) +
              AppDesign.spaceLg,
        );

  /// Opens what a hold on the mixer asked for, once it is on screen.
  void _arrive(
    BuildContext anchor,
    StripElement row,
    ValueChanged<BuildContext> show,
  ) {
    final spot = (channel: channel.key, row: row, key: null, button: null);
    if (!_edit.isAt(spot)) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (anchor.mounted && _edit.arrive(spot)) show(anchor);
    });
  }

  ButtonPlace get _buttonPlace => (sidebar: false, strip: channel.key);

  /// An empty place for a button is there to put one in.
  void _tap(BuildContext anchor, StripElement row) {
    if (row == StripElement.buttons && _edit.buttonsAt(_buttonPlace).isEmpty) {
      if (!gestures.dragging) _edit.point(_buttonPlace);
      return;
    }
    gestures.chosen.value = (kind: _kind, row: row);
    unawaited(_tools(anchor, row));
  }

  Future<void> _channelTools(BuildContext anchor) async => gestures.dragging
      ? null
      : gestures.showMenuOf(
          channel.key,
          () => showAnchoredPopover<void>(
            label: channel.name,
            anchor,
            (context) {
              final key = channel.key;
              final surface = controller.surface;
              final pinned = surface.pins.contains(key);
              Widget tool(String label, IconData icon, VoidCallback? action) =>
                  ConsoleIconButton(
                    label: label,
                    onPressed: action == null
                        ? null
                        : () {
                            Navigator.pop(context);
                            action();
                          },
                    child: Icon(icon),
                  );
              return Padding(
                padding: const EdgeInsets.all(AppDesign.spaceXs),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    if (index case final index?) ...[
                      tool(
                        'Move left',
                        Icons.arrow_back,
                        index > 0
                            ? () => _edit.moveChannel(order, index, index - 1)
                            : null,
                      ),
                      tool(
                        'Move right',
                        Icons.arrow_forward,
                        index + 1 < order.length
                            ? () => _edit.moveChannel(order, index, index + 1)
                            : null,
                      ),
                    ],
                    if (!channel.spacer)
                      tool(
                        pinned ? 'Unpin' : 'Pin on every page',
                        pinned ? Icons.push_pin : Icons.push_pin_outlined,
                        () => _edit.surface(
                          surface.copyWith(
                            pins: pinned
                                ? ([...surface.pins]..remove(key))
                                : [...surface.pins, key],
                          ),
                        ),
                      ),
                    if (index case final index? when !channel.spacer)
                      tool(
                        'Add space before',
                        Icons.space_bar,
                        () => _edit.addSpace(order, index),
                      ),
                    if (index != null && !channel.spacer)
                      tool(
                        'Put on another page',
                        Icons.layers_outlined,
                        () => gestures.showMenuOf(
                          key,
                          () => showPutOnPage(anchor, controller, key),
                        ),
                      ),
                    if (index != null)
                      tool(
                        'Remove from page',
                        Icons.visibility_off_outlined,
                        () => _edit.showChannel(key, false),
                      ),
                  ],
                ),
              );
            },
            width: index == null
                ? AppDesign.touchTarget + AppDesign.spaceSm
                : AppDesign.touchTarget * (channel.spacer ? 3 : 6) +
                      AppDesign.spaceLg,
          ),
        );

  @override
  Widget build(BuildContext context) => gestures.small || channel.spacer
      ? ValueListenableBuilder(
          valueListenable: gestures.menuOf,
          builder: (context, open, strip) => Stack(
            fit: StackFit.expand,
            children: [if (open == channel.key) const EmptySlot(), strip!],
          ),
          child: _small(context),
        )
      : ValueListenableBuilder(
          valueListenable: gestures.chosen,
          builder: (context, chosen, _) =>
              _full(context, chosen?.kind == _kind ? chosen?.row : null),
        );

  /// Beside the panel of a narrow window the rows are too small to touch, so
  /// all of the strip is one target. So is an empty place.
  Widget _small(BuildContext context) => Builder(
    builder: (whole) {
      // The tools of a tall empty place open beside its middle.
      var anchor = whole;
      void open() {
        if (_edit.tab == EditTab.strips && !channel.spacer) {
          _edit.target(kind: _kind);
        } else if (!channel.master) {
          unawaited(_channelTools(anchor));
        }
      }

      return Semantics(
        button: true,
        label: 'Edit ${channel.name}',
        child: Listener(
          onPointerDown: (event) => gestures.press(
            context,
            event,
            onLift,
            axis: event.kind == PointerDeviceKind.mouse ? null : Axis.vertical,
            patient: true,
          ),
          child: ConsoleFocus(
            onTap: open,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: open,
              child: !channel.spacer || gestures.small
                  ? null
                  : Center(
                      child: Builder(
                        builder: (middle) {
                          anchor = middle;
                          return const SizedBox.square(
                            dimension: AppDesign.touchTarget,
                          );
                        },
                      ),
                    ),
            ),
          ),
        ),
      );
    },
  );

  Widget _full(BuildContext context, StripElement? chosen) {
    final palette = ConsolePalette.of(context);
    final shown = rows.keys.toList();
    final faderAt = shown.indexOf(StripElement.fader);
    final fader = rows[StripElement.fader]!.rect;
    final held = gestures.row.value;
    Widget slot(StripElement row) => EditRowSlot(
      key: ValueKey(row),
      gestures: gestures,
      kind: _kind,
      row: row,
      rect: Rect.fromLTRB(
        rows[row]!.rect.left + AppDesign.spaceXs,
        rows[row]!.rect.top,
        rows[row]!.rect.right - AppDesign.spaceXs,
        rows[row]!.rect.bottom,
      ),
      child: row == StripElement.nameplate
          ? _name(context, palette)
          : _row(context, palette, row, chosen: row == chosen),
    );
    return Stack(
      children: [
        // Where the held row will land.
        if (held != null && held.kind == _kind)
          if (rows[held.row]?.rect case final rect?)
            Positioned.fromRect(rect: rect, child: const EmptySlot()),
        for (final row in shown)
          if (row != held?.row && _has(row)) slot(row),
        if (held == null)
          for (final (at, row) in shown.indexed)
            if (row == chosen &&
                at != faderAt &&
                rows[row]!.most > rows[row]!.least &&
                _has(row))
              _heightGrip(context, palette, shown, at, above: at < faderAt),
        if (held == null)
          Positioned(
            left: leftEdge ? 0 : null,
            right: leftEdge ? null : 0,
            width: AppDesign.touchTarget,
            top: fader.center.dy - AppDesign.touchTarget,
            height: AppDesign.touchTarget * 2,
            child: _Grip(
              label: 'Strip width',
              stop: gestures.stop,
              stopped: (kind: null, row: null),
              cursor: SystemMouseCursors.resizeColumn,
              onStep: onWidthStep,
              alignment: leftEdge
                  ? Alignment.centerLeft
                  : Alignment.centerRight,
              onPress: (event) => gestures.press(
                context,
                event,
                onWidth,
                axis: Axis.horizontal,
                handle: true,
              ),
            ),
          ),
        if (held != null && shown.contains(held.row)) slot(held.row),
      ],
    );
  }

  /// Half in the row and half in the one beside it. Only the chosen row has
  /// one, so the rest of both can still be picked up.
  Widget _heightGrip(
    BuildContext context,
    ConsolePalette palette,
    List<StripElement> shown,
    int at, {
    required bool above,
  }) {
    final row = shown[at];
    final rect = rows[row]!.rect;
    const half = AppDesign.touchTarget / 2;
    final edge = above ? rect.bottom : rect.top;
    return Positioned(
      key: ValueKey(('height', row)),
      left: 0,
      right: 0,
      top: edge - half,
      height: AppDesign.touchTarget,
      child: _Grip(
        label: '${row.label} height',
        stop: gestures.stop,
        stopped: (kind: _kind, row: row),
        cursor: SystemMouseCursors.resizeRow,
        alignment: Alignment.center,
        flat: true,
        onPress: (event) => gestures.press(
          context,
          event,
          (at) => _sizeRow(row, above, at),
          axis: Axis.vertical,
          handle: true,
        ),
      ),
    );
  }

  /// Only what can be edited gets a line, inside the gaps between the rows.
  Widget _face(
    ConsolePalette palette,
    StripElement row, {
    bool chosen = false,
    Widget? child,
  }) {
    final held =
        gestures.row.value?.row == row && gestures.row.value?.kind == _kind;
    final tight =
        row == StripElement.pan ||
        row == StripElement.mute ||
        row == StripElement.solo;
    return Padding(
      padding: EdgeInsets.symmetric(
        vertical: tight ? AppDesign.spaceXs / 2 : 0,
      ),
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: AppDesign.radius,
          border: Border.all(
            color: held || chosen
                ? palette.accent
                : palette.mutedText.withValues(alpha: .3),
            width: held ? 2 : 1,
          ),
        ),
        child: child ?? const SizedBox.expand(),
      ),
    );
  }

  Widget _row(
    BuildContext context,
    ConsolePalette palette,
    StripElement row, {
    required bool chosen,
  }) => Builder(
    builder: (anchor) {
      _arrive(anchor, row, (anchor) => _tap(anchor, row));
      return Semantics(
        button: true,
        label: 'Edit ${row.label} row',
        child: MouseRegion(
          cursor: SystemMouseCursors.grab,
          child: Listener(
            onPointerDown: (event) => gestures.press(
              context,
              event,
              (at) => _liftRow(row, at),
              axis: scrolls && event.kind != PointerDeviceKind.mouse
                  ? null
                  : Axis.vertical,
              patient: scrolls,
            ),
            child: ConsoleFocus(
              onTap: () => _tap(anchor, row),
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: () => _tap(anchor, row),
                child: _face(palette, row, chosen: chosen),
              ),
            ),
          ),
        ),
      );
    },
  );

  Widget _name(BuildContext context, ConsolePalette palette) {
    final fixed = channel.master;
    return Builder(
      builder: (anchor) {
        _arrive(anchor, StripElement.nameplate, _channelTools);
        return Semantics(
          button: !fixed,
          label: fixed
              ? 'Move ${channel.name}'
              : 'Move, pin or remove ${channel.name}',
          child: MouseRegion(
            cursor: SystemMouseCursors.grab,
            child: Listener(
              onPointerDown: (event) => gestures.press(context, event, onLift),
              child: ConsoleFocus(
                onTap: fixed ? null : () => _channelTools(anchor),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: fixed ? null : () => _channelTools(anchor),
                  child: _face(
                    palette,
                    StripElement.nameplate,
                    child: Align(
                      alignment: Alignment.topRight,
                      child: Icon(
                        index == null && !fixed
                            ? Icons.push_pin
                            : Icons.drag_indicator,
                        size: AppDesign.iconSize,
                        color: palette.text,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// An edge to drag. Taps go to what is below it. It runs along the whole edge
/// while it is held and cannot go further.
class _Grip extends StatelessWidget {
  final String label;
  final MouseCursor cursor;
  final Alignment alignment;
  final bool flat;
  final ValueListenable<LayoutStop?> stop;
  final LayoutStop stopped;
  final ValueChanged<PointerDownEvent> onPress;
  final ValueChanged<bool>? onStep;
  const _Grip({
    this.onStep,
    required this.label,
    required this.cursor,
    required this.alignment,
    this.flat = false,
    required this.stop,
    required this.stopped,
    required this.onPress,
  });

  @override
  Widget build(BuildContext context) => MouseRegion(
    opaque: false,
    hitTestBehavior: HitTestBehavior.translucent,
    cursor: cursor,
    child: Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: onPress,
      child: Semantics(
        label: label,
        slider: onStep != null,
        onIncrease: onStep == null ? null : () => onStep!(true),
        onDecrease: onStep == null ? null : () => onStep!(false),
        child: ConsoleFocus(
          onStep: onStep,
          child: IgnorePointer(
            child: Align(
              alignment: alignment,
              child: ValueListenableBuilder(
                valueListenable: stop,
                builder: (context, at, _) => Container(
                  width: at == stopped && flat
                      ? double.infinity
                      : flat
                      ? AppDesign.touchTarget
                      : AppDesign.spaceXs,
                  height: at == stopped && !flat
                      ? double.infinity
                      : flat
                      ? AppDesign.spaceSm
                      : AppDesign.touchTarget,
                  margin: flat
                      ? null
                      : const EdgeInsets.symmetric(
                          horizontal: AppDesign.spaceXs,
                        ),
                  decoration: BoxDecoration(
                    color: at == stopped
                        ? ConsolePalette.of(context).text
                        : flat
                        ? ConsolePalette.of(context).accent
                        : ConsolePalette.of(context).mutedText,
                    borderRadius: AppDesign.radius,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );
}
