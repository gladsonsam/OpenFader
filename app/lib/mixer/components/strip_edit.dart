import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../strip_layout.dart';

/// Edit targets on top of a strip. The strip below takes no input.
class StripEditOverlay extends StatefulWidget {
  final MixerController controller;
  final MixerChannel channel;

  /// Where each visible row is, in order from the top.
  final Map<StripElement, Rect> rows;

  /// Position in the reorderable list. Null for a strip that stays in place.
  final int? index;
  final List<String> order;
  final ValueChanged<double>? onWidth;
  final VoidCallback? onWidthEnd;
  const StripEditOverlay({
    super.key,
    required this.controller,
    required this.channel,
    required this.rows,
    this.index,
    this.order = const [],
    this.onWidth,
    this.onWidthEnd,
  });

  @override
  State<StripEditOverlay> createState() => _StripEditOverlayState();
}

class _StripEditOverlayState extends State<StripEditOverlay> {
  StripElement? _held;
  double _travel = 0;

  LayoutEdit get _edit => widget.controller.edit;
  StripKind get _kind => widget.controller.stripKind(widget.channel);

  String _label(StripElement row) =>
      row == StripElement.pan && widget.channel.master
      ? 'Mix picker'
      : row.label;

  List<StripElement> get _rows => widget.rows.keys.toList();

  /// Changes start from the strip that was touched. A choice for one type
  /// moves to the type of this strip.
  void _aim() {
    if (_edit.kind != null && _edit.kind != _kind) _edit.target(kind: _kind);
  }

  void _place(StripElement row, StripElement other, {required bool after}) {
    if (row == other) return;
    _aim();
    final order = [...widget.controller.stripLayout(_kind).order]..remove(row);
    order.insert(order.indexOf(other) + (after ? 1 : 0), row);
    _edit.strips((layout) => layout.withOrder(order));
  }

  /// The row the held one would land next to, from the middle of its box.
  ({StripElement row, bool after})? get _drop {
    final held = _held;
    final box = held == null ? null : widget.rows[held];
    if (box == null) return null;
    final from = _rows.indexOf(held!);
    // The edge that leads the drag decides, so a short row can pass a tall one.
    final y = _travel < 0 ? box.top + _travel : box.bottom + _travel;
    var target = from;
    for (final (index, row) in _rows.indexed) {
      final middle = widget.rows[row]!.center.dy;
      if (index < from && y < middle) {
        target = index;
        break;
      }
      if (index > from && y > middle) target = index;
    }
    return target == from ? null : (row: _rows[target], after: target > from);
  }

  /// Stays open, so a row can be moved or sized in a few quick taps.
  Future<void> _tools(
    BuildContext anchor,
    StripElement row,
  ) => showAnchoredPopover<void>(
    anchor,
    (context) => ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final rows = widget.controller.stripLayout(_kind).visibleOrder;
        final index = rows.indexOf(row);
        final size = widget.controller.stripLayout(_kind).adjustment(row);
        void resize(double by) {
          _aim();
          _edit.strips((layout) => layout.withSize(row, size + by));
        }

        Widget tool(String label, IconData icon, VoidCallback? onTap) =>
            ConsoleIconButton(
              label: label,
              onPressed: onTap,
              child: Opacity(
                opacity: onTap == null ? .3 : 1,
                child: Icon(icon),
              ),
            );
        return Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              if (!row.mandatory)
                tool('Hide ${_label(row)}', Icons.visibility_off_outlined, () {
                  _aim();
                  _edit.strips((layout) => layout.withVisibility(row, false));
                  Navigator.pop(context);
                }),
              tool(
                'Move up',
                Icons.arrow_upward,
                index > 0
                    ? () => _place(row, rows[index - 1], after: false)
                    : null,
              ),
              tool(
                'Move down',
                Icons.arrow_downward,
                index >= 0 && index + 1 < rows.length
                    ? () => _place(row, rows[index + 1], after: true)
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
    width: AppDesign.touchTarget * 5 + AppDesign.spaceLg,
  );

  Future<void> _channelTools(BuildContext anchor) => showAnchoredPopover<void>(
    anchor,
    (context) {
      final index = widget.index;
      final key = widget.channel.key;
      final surface = widget.controller.surface;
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
            child: Opacity(opacity: action == null ? .3 : 1, child: Icon(icon)),
          );
      return Padding(
        padding: const EdgeInsets.all(AppDesign.spaceXs),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            if (index != null) ...[
              tool(
                'Move left',
                Icons.arrow_back,
                index > 0
                    ? () => _edit.moveChannel(widget.order, index, index - 1)
                    : null,
              ),
              tool(
                'Move right',
                Icons.arrow_forward,
                index + 1 < widget.order.length
                    ? () => _edit.moveChannel(widget.order, index, index + 1)
                    : null,
              ),
            ],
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
    width: widget.index == null
        ? AppDesign.touchTarget + AppDesign.spaceSm
        : AppDesign.touchTarget * 4 + AppDesign.spaceLg,
  );

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final drop = _drop;
    final fader = widget.rows[StripElement.fader];
    return Stack(
      children: [
        // The veil is what tells a locked strip from a live one.
        Positioned.fill(
          child: ColoredBox(color: palette.background.withValues(alpha: .4)),
        ),
        for (final MapEntry(key: row, value: rect) in widget.rows.entries)
          Positioned(
            left: AppDesign.spaceXs,
            right: AppDesign.spaceXs,
            top: rect.top + (row == _held ? _travel : 0),
            height: rect.height,
            child: row == StripElement.nameplate
                ? _name(palette)
                : _row(palette, row),
          ),
        if (drop != null)
          Positioned(
            left: 0,
            right: 0,
            top:
                (drop.after
                    ? widget.rows[drop.row]!.bottom
                    : widget.rows[drop.row]!.top) -
                AppDesign.spaceXs / 2,
            height: AppDesign.spaceXs,
            child: ColoredBox(color: palette.accent),
          ),
        if (widget.onWidth case final onWidth? when fader != null)
          Positioned(
            right: 0,
            width: AppDesign.touchTarget / 2,
            top: fader.top,
            height: fader.height,
            child: Semantics(
              label: 'Strip width',
              child: MouseRegion(
                cursor: SystemMouseCursors.resizeColumn,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onHorizontalDragUpdate: (d) => onWidth(d.delta.dx),
                  onHorizontalDragEnd: (_) => widget.onWidthEnd?.call(),
                  onHorizontalDragCancel: widget.onWidthEnd,
                  child: Align(
                    alignment: Alignment.centerRight,
                    child: Container(
                      width: AppDesign.spaceXs,
                      height: AppDesign.touchTarget,
                      margin: const EdgeInsets.only(right: AppDesign.spaceXs),
                      decoration: BoxDecoration(
                        color: palette.mutedText,
                        borderRadius: AppDesign.radius,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }

  BoxDecoration _outline(ConsolePalette palette, bool held) => BoxDecoration(
    color: held ? palette.accent.withValues(alpha: .25) : null,
    borderRadius: AppDesign.radius,
    border: Border.all(color: held ? palette.accent : palette.control),
  );

  Widget _row(ConsolePalette palette, StripElement row) => Builder(
    builder: (anchor) => Semantics(
      button: true,
      label: 'Edit ${_label(row)} row',
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () => _tools(anchor, row),
        onVerticalDragStart: (_) => setState(() {
          _held = row;
          _travel = 0;
        }),
        onVerticalDragUpdate: (d) => setState(() => _travel += d.delta.dy),
        onVerticalDragCancel: () => setState(() => _held = null),
        onVerticalDragEnd: (_) {
          final drop = _drop;
          setState(() => _held = null);
          if (drop != null) _place(row, drop.row, after: drop.after);
        },
        child: DecoratedBox(decoration: _outline(palette, row == _held)),
      ),
    ),
  );

  Widget _name(ConsolePalette palette) {
    final index = widget.index;
    final fixed = widget.channel.master;
    final target = Builder(
      builder: (anchor) => Semantics(
        button: !fixed,
        label: fixed
            ? widget.channel.name
            : 'Move, pin or remove ${widget.channel.name}',
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: fixed ? null : () => _channelTools(anchor),
          child: fixed
              ? const SizedBox.expand()
              : DecoratedBox(
                  decoration: _outline(palette, false),
                  child: Align(
                    alignment: Alignment.topRight,
                    child: Icon(
                      index == null ? Icons.push_pin : Icons.drag_indicator,
                      size: AppDesign.iconSize,
                      color: palette.text,
                    ),
                  ),
                ),
        ),
      ),
    );
    return index == null
        ? target
        : ReorderableDragStartListener(index: index, child: target);
  }
}
