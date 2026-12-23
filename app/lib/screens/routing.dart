// Patch matrix: previews stay local; confirmed edits use the injected store.
// The store retains provider identity, access and stale-operation guards.
import 'dart:math' show max, min;

import 'package:flutter/rendering.dart' show BoxHitTestResult, RenderMetaData;
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import '../core/routing_store.dart';
import '../core/destination_controls.dart';
import '../widgets/destination_control_editor.dart';

enum _SourceAction { unpatch }

class U4RoutingPage extends StatefulWidget {
  final RoutingStore store;
  const U4RoutingPage({super.key, required this.store});

  @override
  State<U4RoutingPage> createState() => _U4RoutingPageState();
}

class _U4RoutingPageState extends State<U4RoutingPage> {
  String? _feedback;
  void _report(String message) {
    if (mounted) setState(() => _feedback = message);
  }

  // The least sizes of the matrix. Text that is larger makes them larger, and
  // columns that leave room share it.
  static const double _leastLabel = 168, _leastCell = 56, _mostCell = 96;
  double _labelWidth = _leastLabel, _cell = _leastCell;
  double _row = _leastCell, _header = 64;

  double _groupLine = 0;
  int _headerLines = 3;
  bool _showsSource = true;

  /// Three rows have to be in view. For that the names of the sources lose a
  /// line first, then the line with the groups goes.
  void _measure(BuildContext context, Size room, int columns, bool grouped) {
    final text = MediaQuery.textScalerOf(context);
    _labelWidth = max(_leastLabel, text.scale(_leastLabel));
    final least = max(_leastCell, text.scale(_leastCell));
    _cell = ((room.width - _labelWidth) / columns)
        .clamp(least, max(least, _mostCell))
        .toDouble();
    final names =
        text.scale(AppDesign.controlLabel + AppDesign.caption) * 1.3 +
        AppDesign.spaceXs;
    _row = max(_leastCell, names);
    final line = text.scale(AppDesign.minorText) * 1.3;
    final groups = grouped
        ? text.scale(AppDesign.caption) * 1.3 + AppDesign.spaceSm
        : 0.0;
    for (final (over, lines) in [
      (groups, 3),
      (groups, 2),
      (0.0, 2),
      (0.0, 1),
    ]) {
      _groupLine = over;
      _headerLines = lines;
      _header = max(
        lines == 3 ? 64 : AppDesign.touchTarget,
        line * lines + AppDesign.spaceSm,
      );
      if (room.height >= over + _header + 3 * _row) break;
    }
    _row = min(
      _row,
      max(
        AppDesign.touchTarget,
        (room.height - _groupLine - _header) / 3,
      ),
    );
    _showsSource = _row >= names;
  }

  final _matrixKey = GlobalKey();
  late final _matrixScroll = ScrollController()..addListener(_moveColumns);
  final _matrixRows = ScrollController();

  // Only the visible part of the matrix is built: a large mixer has several
  // thousand cells. Columns are added a few at a time while scrolling.
  static const _columnStep = 4;
  final _columnsMoved = ValueNotifier(0);
  int _firstColumn = 0;

  int _columnAt(double offset) =>
      (offset / _cell).floor() ~/ _columnStep * _columnStep;

  void _moveColumns() {
    if (_columnAt(max(0, _matrixOffset)) != _firstColumn) {
      _columnsMoved.value++;
    }
  }

  double get _matrixOffset =>
      _matrixScroll.hasClients ? _matrixScroll.offset : 0;

  @override
  void dispose() {
    _matrixScroll.dispose();
    _matrixRows.dispose();
    _columnsMoved.dispose();
    super.dispose();
  }

  RouteStrip? _previewStrip;
  RouteSrcTile? _previewSource;
  String? _previewTarget;
  RouteStrip? _pickedStrip;
  RouteSrcTile? _pickedSource;
  String? _pickedTarget;
  (int, int)? _dragStart;
  List<(int, RouteSrcTile)> _dragPending = [];
  bool _confirming = false;
  ({int applied, int total})? _progress;
  bool _stopping = false;
  bool _pickingSource = false;
  RoutingStore get store => widget.store;
  static const _refused = 'Not now. Check locks and access limits.';

  Offset? _popupPoint;

  Future<T?> _showRoutePopover<T>(
    WidgetBuilder builder, {
    double width = AppDesign.dialogMaxWidth,
    double room = 0,
  }) {
    final box = context.findRenderObject() as RenderBox?;
    final focused = FocusManager.instance.primaryFocus?.context;
    if (_popupPoint == null && focused != null && focused.mounted) {
      return showAnchoredPopover<T>(label: 'Sources', focused, builder, width: width, room: room);
    }
    final point = box != null && _popupPoint != null
        ? box.globalToLocal(_popupPoint!)
        : Offset.zero;
    return showAnchoredPopover<T>(
      label: 'Sources',
      context,
      builder,
      anchorBounds: Rect.fromLTWH(point.dx, point.dy, 0, 0),
      width: width,
      room: room,
    );
  }

  void _preview(RouteStrip strip, RouteSrcTile source) {
    if (_confirming) return;
    setState(() {
      _previewStrip = strip;
      _previewSource = source;
      _previewTarget = store.target;
    });
  }

  void _drag(Offset global) {
    _popupPoint = global;
    final box = _matrixKey.currentContext?.findRenderObject() as RenderBox?;
    if (box == null) return;
    final point = box.globalToLocal(global);
    final column = ((point.dx - _labelWidth) / _cell).floor();
    final row = ((point.dy + _matrixRows.offset) / _row).floor();
    final sources = store.allSrcTiles;
    final strips = store.strips;
    if (point.dx < _labelWidth + _matrixOffset ||
        row < 0 ||
        row >= strips.length ||
        column < 0 ||
        column >= sources.length) {
      setState(() {
        _previewStrip = null;
        _previewSource = null;
        _dragPending = [];
      });
      return;
    }
    _dragStart ??= (row, column);
    final (firstRow, firstColumn) = _dragStart!;
    final rowStep = row >= firstRow ? 1 : -1;
    final sourceStep = column == firstColumn
        ? 0
        : column > firstColumn
        ? 1
        : -1;
    final pending = <(int, RouteSrcTile)>[];
    for (var offset = 0; offset <= (row - firstRow).abs(); offset++) {
      final sourceIndex = firstColumn + offset * sourceStep;
      if (sourceIndex < 0 || sourceIndex >= sources.length) break;
      pending.add((
        strips[firstRow + offset * rowStep].strip,
        sources[sourceIndex],
      ));
    }
    setState(() => _dragPending = pending);
    _preview(strips[row], sources[column]);
  }

  Future<void> _choose(RouteStrip strip, RouteSrcTile source) async {
    if (_confirming) return;
    if (source.mode &&
        !store.strips.any(
          (row) =>
              row.id == strip.id &&
              row.modes.any(
                (mode) =>
                    mode.group == source.group &&
                    mode.index == source.index &&
                    mode.operationKey == source.operationKey,
              ),
        )) {
      _report('Routing changed. Select again.');
      return;
    }
    setState(() {
      _feedback = null;
      _pickedStrip = strip;
      _pickedSource = source;
      _pickedTarget = store.target;
    });
    store.selectStrip(strip.strip);
    final tile = store.allSrcTiles
        .where((t) => _sameSource(t, source))
        .firstOrNull;
    if (tile == null || !store.canPatch) {
      if (mounted) {
        _report(_refused);
      }
      return;
    }
    _preview(strip, tile);
    if (tile.current) return;
    _confirming = true;
    final target = store.target;
    final epoch = store.controlAccessEpoch;
    await _showRoutePopover<void>(
      (sheetContext) => SingleChildScrollView(
        primary: false,
        child: Padding(
          padding: AppDesign.panelPadding,
          child: ListenableBuilder(
            listenable: store,
            builder: (context, _) {
              final valid =
                  store.target == target &&
                  store.canPatch &&
                  store.selectedStrip == strip.strip &&
                  store.controlAccessEpoch == epoch &&
                  store.operationKey == tile.operationKey &&
                  store.allSrcTiles.any(
                    (t) =>
                        t.group == tile.group &&
                        t.index == tile.index &&
                        t.operationKey == tile.operationKey,
                  );
              return Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    strip.name,
                    style: Theme.of(context).textTheme.titleLarge,
                  ),
                  const SizedBox(height: AppDesign.spaceLg),
                  Wrap(
                    crossAxisAlignment: WrapCrossAlignment.center,
                    spacing: AppDesign.spaceMd,
                    children: [
                      Text(strip.sourceDetail),
                      const Icon(Icons.arrow_forward, size: 18),
                      Text(
                        tile.label,
                        style: AppDesign.text(weight: FontWeight.w700),
                      ),
                    ],
                  ),
                  const SizedBox(height: AppDesign.spaceLg),
                  if (!valid) const Text('Routing changed. Select again.'),
                  _reviewActions(sheetContext, valid, () => store.patch(tile)),
                ],
              );
            },
          ),
        ),
      ),
    );
    if (mounted) {
      setState(() {
        _confirming = false;
        _previewStrip = null;
        _previewSource = null;
      });
    }
  }

  Widget _reviewActions(
    BuildContext sheetContext,
    bool valid,
    VoidCallback apply,
  ) => Padding(
    padding: const EdgeInsets.only(top: AppDesign.spaceSm),
    child: Wrap(
      alignment: WrapAlignment.end,
      spacing: AppDesign.spaceMd,
      children: [
        ConsoleButton(
          variant: ConsoleButtonVariant.quiet,
          size: ConsoleButtonSize.regular,
          onPressed: () => Navigator.pop(sheetContext),
          label: 'Cancel',
        ),
        ConsoleButton(
          variant: ConsoleButtonVariant.primary,
          size: ConsoleButtonSize.regular,
          onPressed: valid
              ? () {
                  apply();
                  Navigator.pop(sheetContext);
                }
              : null,
          label: 'Apply',
        ),
      ],
    ),
  );

  /// The group of destinations to patch. All of them stand side by side where
  /// there is room.
  Widget _targetSelector() => LayoutBuilder(
    builder: (context, box) {
      final style = AppDesign.type(
        AppDesign.controlLabel,
        weight: FontWeight.w600,
      );
      final painter = TextPainter(
        textDirection: Directionality.of(context),
        textScaler: MediaQuery.textScalerOf(context),
      );
      var needed = 0.0;
      for (final target in store.targets) {
        painter
          ..text = TextSpan(text: target.label, style: style)
          ..layout();
        needed +=
            painter.width.ceil() + 2 * AppDesign.spaceMd + AppDesign.spaceSm;
      }
      painter.dispose();
      if (needed <= box.maxWidth) {
        return Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final target in store.targets)
              ConsoleKey(
                toggle: true,
                on: target.key == store.target,
                outlined: true,
                label: target.label,
                semanticLabel: 'Patch ${target.label}',
                onPressed: () => _selectTarget(target.key),
              ),
          ],
        );
      }
      final open = store.targets
          .where((target) => target.key == store.target)
          .firstOrNull;
      return Builder(
        builder: (anchor) => ConsoleChoiceRow(
          label: 'Patch',
          value: open?.label ?? 'Choose group',
          semanticLabel: 'Routing group',
          onTap: () async {
            final key = await showAnchoredMenu<String>(anchor, [
              for (final target in store.targets)
                CheckedPopupMenuItem(
                  value: target.key,
                  checked: target.key == store.target,
                  height: AppDesign.controlHeight,
                  child: Text(target.label),
                ),
            ]);
            if (mounted && key != null) _selectTarget(key);
          },
        ),
      );
    },
  );

  void _selectTarget(String key) {
    if (key == store.target || !store.targets.any((t) => t.key == key)) return;
    setState(() {
      _previewStrip = null;
      _previewSource = null;
      _feedback = null;
      _pickedStrip = null;
      _pickedSource = null;
      _dragStart = null;
      _dragPending = [];
    });
    store.selectTarget(key);
  }

  /// What is routed, and below it the destinations on a surface of their own.
  Widget _page(Widget body, {bool columns = false}) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceMd),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        ConsoleSections(children: [_targetBar()]),
        Expanded(
          child: Align(
            alignment: Alignment.topCenter,
            child: ConsoleSections(
              children: [if (columns) const _RouteColumns(), body],
            ),
          ),
        ),
      ],
    ),
  );

  /// As tall as its rows, up to the height of the page.
  Widget _rows(int count, Widget Function(int index) row) => Flexible(
    child: ListView.separated(
      shrinkWrap: true,
      padding: EdgeInsets.zero,
      itemCount: count,
      separatorBuilder: (context, _) => ColoredBox(
        color: ConsolePalette.of(context).line,
        child: const SizedBox(height: 1),
      ),
      itemBuilder: (_, index) => row(index),
    ),
  );

  Widget _modeRows() {
    final p = ConsolePalette.of(context);
    final strips = [
      for (final strip in store.strips)
        if (strip.modes.isNotEmpty) strip,
    ];
    return _page(
      _rows(strips.length, (index) {
        final strip = strips[index];
        return LayoutBuilder(
          builder: (context, bounds) => SizedBox(
            height: ConsoleSectionRow.heightOf(context) + AppDesign.spaceXs,
            child: Row(children: [
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceMd,
                  ),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: ConsoleText(
                      strip.name,
                      role: ConsoleTextRole.controlLabel,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ),
              Container(
                width: min(400.0, bounds.maxWidth * .6),
                padding: const EdgeInsets.only(right: AppDesign.spaceSm),
                child: strip.sourceKey == null
                    ? Center(
                        child: Text(
                          '–',
                          style: TextStyle(color: p.mutedText),
                        ),
                      )
                    : Row(
                        spacing: AppDesign.spaceXs,
                        children: [
                          for (final mode in strip.modes)
                            Expanded(child: _modeCell(strip, mode)),
                        ],
                      ),
              ),
            ]),
          ),
        );
      }),
    );
  }

  // A column of normal modes stays quiet, so that the others stand out.
  Widget _modeCell(RouteStrip strip, RouteSrcTile mode) {
    final p = ConsolePalette.of(context);
    return ConsoleKey(
      expand: true,
      toggle: true,
      on: strip.isRoutedFrom(mode),
      outlined: !mode.normal,
      onColor: mode.normal ? p.selected : null,
      foreground: mode.normal ? p.text : null,
      label: mode.label,
      semanticLabel: '${strip.name}, ${mode.label}',
      horizontalPadding: AppDesign.spaceXs,
      onPressed: () => _choose(strip, mode),
    );
  }

  List<RouteSrcTile> _commonModes() {
    final rows = store.strips;
    if (rows.isEmpty) return const [];
    return [
      for (final candidate in rows.first.modes)
        if (rows.every(
          (row) => row.modes.any(
            (mode) =>
                candidate.group == mode.group &&
                candidate.index == mode.index &&
                (candidate.batchLabel ?? candidate.label) ==
                    (mode.batchLabel ?? mode.label),
          ),
        ))
          candidate,
    ];
  }

  // Progress lies over the bar, whose keys wait for it anyway.
  Widget _targetBar() => Stack(
    children: [
      Padding(
        padding: AppDesign.panelPadding,
        child: Row(spacing: AppDesign.spaceSm, children: [
          Expanded(child: _targetSelector()),
          // Without a mode that every row has there is nothing to map.
          if (!store.isModeSelector ||
              store.strips.isEmpty ||
              _commonModes().isNotEmpty)
            _mapButton(),
        ]),
      ),
      if (_progress case final progress?)
        Positioned.fill(
          child: ColoredBox(
            color: ConsolePalette.of(context).well,
            child: _mapProgress(progress.applied, progress.total),
          ),
        ),
    ],
  );

  Widget _mapButton() => Builder(
    builder: (anchor) {
      final unavailable =
          _confirming ||
          (store.isModeSelector
              ? _commonModes().isEmpty
              : store.strips.isEmpty || store.allSrcTiles.isEmpty);
      return ConsoleKey(
        onPressed: unavailable ? null : () => _quickMap(anchor),
        icon: Icons.alt_route,
        label: 'Patch all',
      );
    },
  );

  Future<void> _quickMap(BuildContext anchor) async {
    final target = store.target;
    if (store.isModeSelector) {
      final source = await showAnchoredMenu<RouteSrcTile>(anchor, [
        for (final source in _commonModes())
          PopupMenuItem(
            height: 52,
            value: source,
            child: Text('All ${source.batchLabel ?? source.label}'),
          ),
      ]);
      if (mounted && source != null && store.target == target) {
        await _reviewMappings([
          for (final strip in store.strips) (strip.strip, source),
        ]);
      }
      return;
    }
    final mode = await showAnchoredMenu<String>(anchor, [
      PopupMenuItem(
        height: 56,
        value: 'forward',
        child: ListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('1:1'),
          subtitle: Text('${store.groupLabel(store.groups.first)}, in order'),
        ),
      ),
      PopupMenuItem(
        height: 56,
        value: 'reverse',
        child: ListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Reverse 1:1'),
          subtitle: Text(
            '${store.groupLabel(store.groups.first)}, reverse order',
          ),
        ),
      ),
      if (_pickedTarget == store.target &&
          _pickedStrip != null &&
          _pickedSource != null)
        PopupMenuItem(
          height: 64,
          value: 'selected',
          child: ListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('1:1 from selected point'),
            subtitle: Text('${_pickedSource!.label} to ${_pickedStrip!.name}'),
          ),
        ),
    ]);
    if (store.target != target) return;
    if (!mounted || mode == null) return;
    final strips = store.strips;
    // Presets stay within a single bank instead of spilling into USB/network.
    final sourceGroup = mode == 'selected'
        ? _pickedSource?.group
        : store.groups.firstOrNull;
    final sources = store.allSrcTiles
        .where((s) => s.group == sourceGroup)
        .toList();
    final firstRow = mode == 'selected'
        ? strips.indexWhere((s) => s.id == _pickedStrip?.id)
        : 0;
    final firstColumn = mode == 'selected'
        ? sources.indexWhere((s) => _sameSource(_pickedSource, s))
        : 0;
    if (firstRow < 0 || firstColumn < 0) return;
    var count = min(strips.length - firstRow, sources.length - firstColumn);
    if (mode == 'selected' && count > 1) {
      if (!anchor.mounted) return;
      // A drag ends where the finger does. Here the last row is chosen.
      final last = await showAnchoredMenu<int>(anchor, [
        for (final i in [count - 1, for (var i = 1; i < count - 1; i++) i])
          PopupMenuItem(
            height: 52,
            value: i,
            child: Text(
              '${i == count - 1 ? 'All up to' : 'Up to'} '
              '${strips[firstRow + i].name}',
            ),
          ),
      ]);
      if (!mounted || last == null || store.target != target) return;
      count = last + 1;
    }
    await _reviewMappings([
      for (var i = 0; i < count; i++)
        (
          strips[firstRow + i].strip,
          sources[firstColumn + (mode == 'reverse' ? count - 1 - i : i)],
        ),
    ]);
  }

  Future<void> _reviewMappings(List<(int, RouteSrcTile)> mappings) async {
    if (_confirming) return;
    final plan = store.planMappings(mappings);
    final changes = plan?.where((row) => row.changes).toList();
    if (plan == null || changes == null || changes.isEmpty) {
      _report(
        plan == null
            ? _refused
            : 'Routes already match.',
      );
      return;
    }
    _confirming = true;
    final target = store.target;
    final count = changes.length;
    var approved = false;
    const room = AppDesign.touchTarget * 10;
    await _showRoutePopover<void>(
      room: room,
      (sheetContext) => ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: room),
        child: SafeArea(
          child: Padding(
            padding: AppDesign.panelPadding,
            child: ListenableBuilder(
              listenable: store,
              builder: (context, _) {
                final valid =
                    store.target == target && store.planIsCurrent(plan);
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Text(
                      count == 1 ? '1 change' : '$count changes',
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                    const SizedBox(height: AppDesign.spaceXs),
                    Flexible(
                      child: ConsoleMoreBelow(
                        child: ListView.builder(
                          shrinkWrap: true,
                          padding: EdgeInsets.zero,
                          itemCount: count,
                          itemBuilder: (context, i) {
                            final change = changes[i];
                            return Padding(
                              padding: const EdgeInsets.symmetric(
                                vertical: AppDesign.spaceXs,
                              ),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  ConsoleText(
                                    change.destination.name,
                                    role: ConsoleTextRole.controlLabel,
                                  ),
                                  ConsoleText(
                                    '${change.destination.sourceDetail} → ${change.source.label}',
                                    role: ConsoleTextRole.caption,
                                    tone: ConsoleTextTone.muted,
                                  ),
                                ],
                              ),
                            );
                          },
                        ),
                      ),
                    ),
                    if (!valid) const Text('Routing changed. Select again.'),
                    _reviewActions(sheetContext, valid, () => approved = true),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
    if (!mounted) return;
    if (!approved) {
      setState(() => _confirming = false);
      return;
    }
    setState(() {
      _feedback = null;
      _stopping = false;
      _progress = (applied: 0, total: count);
    });
    try {
      final result = await store.applyPlan(
        plan,
        stopped: () => !mounted || _stopping || store.target != target,
        onProgress: (applied) {
          if (mounted) {
            setState(() => _progress = (applied: applied, total: count));
          }
        },
      );
      if (target == store.target && result.issue != null) {
        _report('${result.issue} · ${result.applied}/$count');
      }
    } finally {
      if (mounted) {
        setState(() {
          _progress = null;
          _confirming = false;
        });
      }
    }
  }

  Widget _mapProgress(int applied, int total) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
    child: Row(
      spacing: AppDesign.spaceMd,
      children: [
        Expanded(
          child: LinearProgressIndicator(
            value: applied / total,
            semanticsLabel: 'Routing progress',
          ),
        ),
        Semantics(liveRegion: true, child: Text('$applied/$total')),
        ConsoleKey(
          icon: Icons.stop_rounded,
          label: _stopping ? 'Stopping' : 'Stop',
          onPressed: _stopping ? null : () => setState(() => _stopping = true),
        ),
      ],
    ),
  );

  void _finishDrag() {
    final pending = List<(int, RouteSrcTile)>.of(_dragPending);
    final strip = _previewStrip;
    final source = _previewSource;
    final current = _previewTarget == store.target;
    setState(() {
      _dragStart = null;
      _dragPending = [];
    });
    if (!current || strip == null || source == null) return;
    if (pending.length > 1) {
      _reviewMappings(pending);
    } else {
      _choose(strip, source);
    }
  }

  Widget _mobileRoutes() {
    final strips = store.strips;
    return _page(
      columns: strips.isNotEmpty,
      strips.isEmpty
          ? const Expanded(
              child: ConsoleStatus(
                label: 'Loading destinations',
                loading: true,
                framed: false,
              ),
            )
          : _rows(
              strips.length,
              (index) => _RouteRow(
                number: index + 1,
                strip: strips[index],
                onTap: () => _pickSource(strips[index]),
              ),
            ),
    );
  }

  /// Over the sources of a group. A line parts one without a name from the
  /// group before it.
  Widget _sourceHeading(String? title, bool follows) => Padding(
    padding: EdgeInsets.fromLTRB(
      AppDesign.spaceMd,
      follows ? AppDesign.spaceMd : AppDesign.spaceSm,
      AppDesign.spaceMd,
      title == null && !follows ? 0 : AppDesign.spaceXs,
    ),
    child: title != null
        ? Semantics(
            header: true,
            child: ConsoleText(
              title,
              role: ConsoleTextRole.controlLabel,
              weight: FontWeight.w600,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          )
        : follows
        ? const ConsoleSectionLine()
        : null,
  );

  Widget _sourceTile(
    ConsolePalette p,
    RouteSrcTile tile, {
    required bool active,
    required VoidCallback? onTap,
  }) => MetaData(
    // For the finger of a drag. The space around a tile counts as well.
    metaData: tile,
    behavior: HitTestBehavior.opaque,
    child: Padding(
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      child: Material(
        animationDuration: Duration.zero,
        clipBehavior: Clip.antiAlias,
        shape: RoundedRectangleBorder(
          borderRadius: AppDesign.actionCorners,
          side: active
              ? BorderSide(color: p.accent, width: 2)
              : tile.current
              ? BorderSide(color: p.selectedLine, width: p.selectedWidth)
              : BorderSide(color: p.keyBorder),
        ),
        color: tile.current || active ? p.selected : p.keyFill,
        child: InkWell(
          onTap: onTap,
          child: Semantics(
            label: tile.label,
            button: true,
            enabled: onTap != null,
            selected: tile.current,
            excludeSemantics: true,
            child: Stack(
              fit: StackFit.expand,
              children: [
                Padding(
                  padding: const EdgeInsets.all(AppDesign.spaceSm),
                  child: Center(
                    child: ConsoleFitText(
                      [tile.label],
                      wrap: true,
                      style: AppDesign.text(
                        size: AppDesign.smallLabel,
                        weight: FontWeight.w600,
                        color: p.text,
                      ),
                    ),
                  ),
                ),
                if (tile.current)
                  Positioned(
                    top: AppDesign.spaceXs,
                    right: AppDesign.spaceXs,
                    child: Icon(
                      Icons.check,
                      size: AppDesign.spaceMd,
                      color: p.selectedLine,
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    ),
  );

  Future<void> _pickSource(RouteStrip strip) async {
    if (_pickingSource || _confirming) return;
    _pickingSource = true;
    store.selectStrip(strip.strip);
    final target = store.target;
    final operation = store.operationKey;
    final gridKey = GlobalKey();
    final scroll = ScrollController();
    RouteSrcTile? preview;
    // Finish the picker before opening any editor. A successful write
    // changes the operation key and must retire this picker's old selection.
    final epoch = store.controlAccessEpoch;
    final source = await _showRoutePopover<Object>(
      room: AppDesign.touchTarget * 8,
      (sheetContext) => SizedBox(
        height: AppDesign.touchTarget * 12,
        child: SafeArea(
          child: StatefulBuilder(
            builder: (context, update) {
              return ListenableBuilder(
                listenable: store,
                builder: (context, _) {
                  final p = ConsolePalette.of(context);
                  // Two lines between the insets.
                  final tileHeight = max<double>(
                    72,
                    MediaQuery.textScalerOf(context).scale(AppDesign.space2xl) +
                        AppDesign.spaceXl,
                  );
                  final tiles = store.allSrcTiles;
                  final valid =
                      store.target == target &&
                      store.selectedStrip == strip.strip &&
                      store.operationKey == operation &&
                      store.controlAccessEpoch == epoch &&
                      store.canPatch;
                  void drag(Offset global) {
                    final box =
                        gridKey.currentContext?.findRenderObject()
                            as RenderBox?;
                    if (box == null) return;
                    // What is drawn there, as names stand between the tiles.
                    final hit = BoxHitTestResult();
                    box.hitTest(hit, position: box.globalToLocal(global));
                    RouteSrcTile? under;
                    for (final entry in hit.path) {
                      if (entry.target case RenderMetaData(
                        metaData: final RouteSrcTile tile,
                      )) {
                        under = tile;
                        break;
                      }
                    }
                    update(() => preview = under);
                  }

                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(
                          AppDesign.spaceMd,
                          AppDesign.spaceMd,
                          AppDesign.spaceMd - AppDesign.keyAir,
                          AppDesign.spaceMd,
                        ),
                        child: Row(
                          children: [
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    strip.name,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: Theme.of(context)
                                        .textTheme
                                        .titleLarge,
                                  ),
                                  const SizedBox(height: AppDesign.spaceXs),
                                  ConsoleShrink(child: Text(
                                    preview == null
                                        ? strip.sourceDetail
                                        : '${strip.sourceDetail} → ${preview!.label}',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: preview == null
                                          ? p.mutedText
                                          : p.accent,
                                    ),
                                  )),
                                ],
                              ),
                            ),
                            ConsoleIconButton(
                              label: 'Close',
                              child: const Icon(Icons.close),
                              onPressed: () => Navigator.pop(sheetContext),
                            ),
                          ],
                        ),
                      ),
                      if (store.canClear ||
                          store.routingControls.isNotEmpty) ...[
                        ColoredBox(
                          color: p.line,
                          child: const SizedBox(height: 1),
                        ),
                        Padding(
                          padding: AppDesign.panelPadding,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            spacing: AppDesign.spaceSm,
                            children: [
                              for (final control in store.routingControls)
                                if (!control.readOnly)
                                  ConsoleChoiceRow(
                                    label: control.label,
                                    value: control.valueLabel ?? '–',
                                    onTap:
                                        valid &&
                                            control.value != null &&
                                            store.routingControlIsCurrent(
                                              control,
                                            )
                                        ? () => Navigator.pop(
                                            sheetContext,
                                            control,
                                          )
                                        : null,
                                  ),
                              if (store.canClear)
                                ConsoleKey(
                                  expand: true,
                                  icon: Icons.link_off,
                                  onPressed: valid
                                      ? () => Navigator.pop(
                                          sheetContext,
                                          _SourceAction.unpatch,
                                        )
                                      : null,
                                  label: 'Unpatch',
                                ),
                            ],
                          ),
                        ),
                        ColoredBox(
                          color: p.line,
                          child: const SizedBox(height: 1),
                        ),
                      ],
                      if (!valid)
                        const Padding(
                          padding: AppDesign.panelPadding,
                          child: Text(
                            'Routing changed. Select again.',
                          ),
                        ),
                      Expanded(
                        child: GestureDetector(
                          onLongPressStart: valid
                              ? (d) => drag(d.globalPosition)
                              : null,
                          onLongPressMoveUpdate: valid
                              ? (d) => drag(d.globalPosition)
                              : null,
                          onLongPressCancel: () =>
                              update(() => preview = null),
                          onLongPressEnd: valid
                              ? (_) {
                                  if (preview != null && !preview!.current) {
                                    Navigator.pop(sheetContext, preview);
                                  }
                                }
                              : null,
                          child: CustomScrollView(
                            key: gridKey,
                            controller: scroll,
                            slivers: [
                              for (final (i, group) in _sourceGroups(
                                store,
                                tiles,
                              ).indexed) ...[
                                SliverToBoxAdapter(
                                  child: _sourceHeading(group.title, i > 0),
                                ),
                                SliverPadding(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: AppDesign.spaceSm,
                                  ),
                                  sliver: SliverGrid.builder(
                                    gridDelegate:
                                        SliverGridDelegateWithFixedCrossAxisCount(
                                          crossAxisCount: 4,
                                          mainAxisExtent: tileHeight,
                                        ),
                                    itemCount: group.tiles.length,
                                    itemBuilder: (context, index) {
                                      final tile = group.tiles[index];
                                      return _sourceTile(
                                        p,
                                        tile,
                                        active: _sameSource(preview, tile),
                                        onTap: valid && !tile.current
                                            ? () => Navigator.pop(
                                                sheetContext,
                                                tile,
                                              )
                                            : null,
                                      );
                                    },
                                  ),
                                ),
                              ],
                              const SliverToBoxAdapter(
                                child: SizedBox(height: AppDesign.spaceSm),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ],
                  );
                },
              );
            },
          ),
        ),
      ),
    );
    // It is still in place in this frame.
    WidgetsBinding.instance.addPostFrameCallback((_) => scroll.dispose());
    _pickingSource = false;
    if (!mounted || source == null) return;
    if (store.target != target ||
        store.selectedStrip != strip.strip ||
        store.operationKey != operation ||
        store.controlAccessEpoch != epoch ||
        !store.canPatch) {
      _report('Route changed. Reopen to edit.');
      return;
    }
    if (source is DestinationControlVm) {
      await _editControl(source);
    } else if (source == _SourceAction.unpatch && store.canClear) {
      await _confirmClear();
    } else if (source is RouteSrcTile) {
      await _choose(strip, source);
    }
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: ConsolePalette.of(context).page,
    body: Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onKeyEvent: (_, _) {
        _popupPoint = null;
        return KeyEventResult.ignored;
      },
      child: Listener(
        onPointerDown: (event) => _popupPoint = event.position,
        child: SafeArea(
          child: Column(
            children: [
              ConsoleFeedback(message: _feedback),
              Expanded(
                child: ListenableBuilder(
                  listenable: store,
                  builder: (context, _) {
                    if (!store.routingSupported) {
                      return const ConsoleStatus(
                        label: 'No routing for this mixer',
                        icon: Icons.cable_outlined,
                      );
                    }
                    if (store.unavailableReason case final reason?) {
                      return _page(
                        Expanded(
                          child: ConsoleStatus(
                            label: 'Not available',
                            detail: reason,
                            framed: false,
                          ),
                        ),
                      );
                    }
                    if (store.isModeSelector) return _modeRows();
                    if (MediaQuery.sizeOf(context).width <
                        AppDesign.phoneBreakpoint) {
                      return _mobileRoutes();
                    }
                    return _matrix();
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    ),
  );

  Widget _matrix() {
    final p = ConsolePalette.of(context);
    final strips = store.strips;
    final sources = store.allSrcTiles;
    final groups = _sourceGroups(store, sources);
    final activeStrip = _previewStrip ?? _pickedStrip;
    final activeSource = _previewSource ?? _pickedSource;
    final activeTarget = _previewStrip == null ? _pickedTarget : _previewTarget;
    final preview =
        activeTarget == store.target &&
        strips.any((s) => s.id == activeStrip?.id) &&
        sources.any((s) => _sameSource(activeSource, s));
    return _page(
      Expanded(
        child: sources.isEmpty || strips.isEmpty
            ? const ConsoleStatus(
                label: 'Loading routing',
                loading: true,
                framed: false,
              )
            : LayoutBuilder(
                builder: (context, box) {
                  _measure(
                    context,
                    box.biggest,
                    sources.length,
                    groups.any((group) => group.title != null),
                  );
                  return Scrollbar(
                    controller: _matrixScroll,
                    child: SingleChildScrollView(
                      controller: _matrixScroll,
                      scrollDirection: Axis.horizontal,
                      child: SizedBox(
                        width: _labelWidth + sources.length * _cell,
                        child: ValueListenableBuilder(
                          valueListenable: _columnsMoved,
                          builder: (context, _, _) => _matrixWindow(
                            p,
                            strips,
                            sources,
                            groups,
                            box.maxWidth,
                            preview ? activeStrip : null,
                            preview ? activeSource : null,
                          ),
                        ),
                      ),
                    ),
                  );
                },
              ),
      ),
    );
  }

  Widget _matrixWindow(
    ConsolePalette p,
    List<RouteStrip> strips,
    List<RouteSrcTile> sources,
    List<_SourceGroup> groups,
    double width,
    RouteStrip? activeStrip,
    RouteSrcTile? activeSource,
  ) {
    final furthest = _labelWidth + sources.length * _cell - width;
    _firstColumn = _columnAt(_matrixOffset.clamp(0, max(0, furthest)));
    final count = (width - _labelWidth) / _cell;
    final columns = sources
        .skip(_firstColumn)
        .take(max(0, count).ceil() + _columnStep + 1)
        .toList();
    return Column(
      children: [
        _matrixRow(
          _gridCell(
            p,
            SizedBox(
              width: _labelWidth,
              height: _groupLine + _header,
              child: const Padding(
                padding: EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: ConsoleText(
                    'Destination',
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.muted,
                  ),
                ),
              ),
            ),
          ),
          [
            for (final group in groups)
              if (_span(group, columns.length) case final span?)
                Column(
                  children: [
                    if (_groupLine > 0) _groupCell(p, group, span),
                    Row(
                      children: [
                      for (final source in columns.sublist(
                        span.first - _firstColumn,
                        span.end - _firstColumn,
                      ))
                        Tooltip(
                          message: source.label,
                          child: _gridCell(
                            p,
                            Container(
                              width: _cell,
                              height: _header,
                              alignment: Alignment.center,
                              padding: const EdgeInsets.all(AppDesign.spaceXs),
                              color: _sameSource(activeSource, source)
                                  ? p.selected
                                  : p.well,
                              child: Text(
                                source.label,
                                textAlign: TextAlign.center,
                                maxLines: _headerLines,
                                overflow: TextOverflow.ellipsis,
                                style: AppDesign.text(
                                  size: AppDesign.minorText,
                                  weight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
          ],
        ),
        Expanded(
          child: GestureDetector(
            onLongPressStart: (d) {
              _dragStart = null;
              _dragPending = [];
              _drag(d.globalPosition);
            },
            onLongPressMoveUpdate: (d) => _drag(d.globalPosition),
            onLongPressCancel: () => setState(() {
              _previewStrip = null;
              _previewSource = null;
              _dragStart = null;
              _dragPending = [];
            }),
            onLongPressEnd: (_) => _finishDrag(),
            child: ListView.builder(
              key: _matrixKey,
              controller: _matrixRows,
              padding: EdgeInsets.zero,
              itemExtent: _row,
              itemCount: strips.length,
              itemBuilder: (context, index) {
                final strip = strips[index];
                final rowActive = activeStrip?.id == strip.id;
                return _matrixRow(_destinationLabel(strip, rowActive), [
                  for (final source in columns)
                    _matrixCell(
                      p,
                      strip,
                      source,
                      rowActive: rowActive,
                      columnActive: _sameSource(activeSource, source),
                    ),
                ]);
              },
            ),
          ),
        ),
      ],
    );
  }

  /// The columns of [group] among those that are built.
  ({int first, int end})? _span(_SourceGroup group, int count) {
    final first = max(group.first, _firstColumn);
    final end = min(group.first + group.tiles.length, _firstColumn + count);
    return first < end ? (first: first, end: end) : null;
  }

  /// The name of a group over its columns. It stays in view while they scroll.
  Widget _groupCell(
    ConsolePalette p,
    _SourceGroup group,
    ({int first, int end}) span,
  ) {
    final width = (span.end - span.first) * _cell;
    return _gridCell(
      p,
      Container(
        width: width,
        height: _groupLine,
        color: p.well,
        child: AnimatedBuilder(
          animation: _matrixScroll,
          builder: (context, child) => Padding(
            padding: EdgeInsets.only(
              left:
                  AppDesign.spaceSm +
                  (_matrixOffset - span.first * _cell).clamp(0.0, width - _cell),
              right: AppDesign.spaceXs,
            ),
            child: child,
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: ConsoleText(
              group.title ?? '',
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ),
      ),
    );
  }

  /// Hairlines at the right and below, over the cell.
  Widget _gridCell(ConsolePalette p, Widget child) => DecoratedBox(
    position: DecorationPosition.foreground,
    decoration: BoxDecoration(
      border: Border(
        right: BorderSide(color: p.line),
        bottom: BorderSide(color: p.line),
      ),
    ),
    child: child,
  );

  Widget _matrixCell(
    ConsolePalette p,
    RouteStrip strip,
    RouteSrcTile source, {
    required bool rowActive,
    required bool columnActive,
  }) {
    final connected = strip.isRoutedFrom(source);
    final planned = _dragPending.any(
      (m) => m.$1 == strip.strip && _sameSource(m.$2, source),
    );
    final highlighted = rowActive && columnActive || planned;
    return MouseRegion(
      onEnter: (_) => _preview(strip, source),
      onExit: (_) {
        if (!_confirming) {
          setState(() {
            _previewStrip = null;
            _previewSource = null;
          });
        }
      },
      child: Semantics(
        label: '${source.label} to ${strip.name}',
        button: true,
        selected: connected,
        child: SizedBox(
          width: _cell,
          height: _row,
          child: _gridCell(
            p,
            Material(
              animationDuration: Duration.zero,
              color: connected
                  ? p.accentFill
                  : highlighted || rowActive || columnActive
                  ? p.selected
                  : p.well,
              shape: highlighted ? Border.all(color: p.accent, width: 2) : null,
              child: InkWell(
                onTap: () => _choose(strip, source),
                child: Center(
                  child: Icon(
                    connected
                        ? Icons.check_rounded
                        : highlighted
                        ? Icons.add
                        : Icons.circle_outlined,
                    size: connected || highlighted ? 22 : 10,
                    color: connected
                        ? p.onAccent
                        : highlighted
                        ? p.accent
                        : p.mutedText,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  // The cells share one horizontal viewport. Counter its translation for the
  // label so fast scrolling never separates a destination from its row.
  Widget _matrixRow(Widget label, List<Widget> cells) => Stack(
    children: [
      Row(
        children: [
          SizedBox(width: _labelWidth + _firstColumn * _cell),
          ...cells,
        ],
      ),
      Positioned.fill(
        child: AnimatedBuilder(
          animation: _matrixScroll,
          builder: (context, child) => Transform.translate(
            offset: Offset(_matrixOffset, 0),
            child: child,
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: ColoredBox(
              color: ConsolePalette.of(context).well,
              child: label,
            ),
          ),
        ),
      ),
    ],
  );

  Widget _destinationLabel(RouteStrip strip, bool active) => SizedBox(
    width: _labelWidth,
    height: _row,
    child: Builder(
      builder: (anchor) {
        final p = ConsolePalette.of(anchor);
        return _gridCell(
          p,
          Material(
            animationDuration: Duration.zero,
            color: active ? p.selected : p.well,
            child: MergeSemantics(
              child: Semantics(
                button: strip.hasOptions,
                child: InkWell(
                  onTap: strip.hasOptions
                      ? () => _destinationOptions(anchor, strip)
                      : null,
                  child: Padding(
                    padding: const EdgeInsets.only(
                      left: AppDesign.spaceMd,
                      right: AppDesign.spaceXs,
                    ),
                    child: Row(
                      children: [
                        Expanded(
                          child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              ConsoleShrink(
                                child: ConsoleText(
                                  strip.name,
                                  role: ConsoleTextRole.controlLabel,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                              if (_showsSource)
                                ConsoleShrink(
                                  child: ConsoleText(
                                    strip.sourceDetail,
                                    role: ConsoleTextRole.caption,
                                    tone: ConsoleTextTone.muted,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                            ],
                          ),
                        ),
                        SizedBox(
                          width: AppDesign.iconSize,
                          child: strip.hasOptions
                              ? const Icon(
                                  Icons.arrow_drop_down,
                                  size: AppDesign.iconSize,
                                )
                              : null,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    ),
  );

  Future<void> _destinationOptions(
    BuildContext anchor,
    RouteStrip strip,
  ) async {
    store.selectStrip(strip.strip);
    final target = store.target;
    final key = store.operationKey;
    final epoch = store.controlAccessEpoch;
    final snapshot = [
      for (final control in store.routingControls)
        if (!control.readOnly) control,
    ];
    if (!store.canClear && snapshot.isEmpty) return;
    final choice = !store.canClear && snapshot.length == 1
        ? 'control:${snapshot.single.id}'
        : await showAnchoredMenu<String>(anchor, [
            if (store.canClear)
              const PopupMenuItem(
                value: 'clear',
                height: 48,
                child: Text('Unpatch'),
              ),
            for (final control in snapshot)
              PopupMenuItem(
                value: 'control:${control.id}',
                height: 48,
                enabled:
                    control.value != null &&
                    store.routingControlIsCurrent(control),
                child: Text(
                  '${control.label}: ${control.valueLabel ?? '–'}',
                ),
              ),
          ]);
    if (!mounted ||
        choice == null ||
        target != store.target ||
        key != store.operationKey ||
        epoch != store.controlAccessEpoch) {
      return;
    }
    if (choice == 'clear') {
      if (!store.canClear) return;
      await _confirmClear();
    } else if (choice.startsWith('control:')) {
      final id = choice.substring('control:'.length);
      final current = snapshot.where((control) => control.id == id).firstOrNull;
      if (current != null) await _editControl(current);
    }
  }

  Future<void> _editControl(DestinationControlVm control) async {
    if (control.value == null || !store.routingControlIsCurrent(control)) {
      _report('Route changed. Reopen to edit.');
      return;
    }
    await showConsoleDialog<void>(
      context,
      barrierDismissible: false,
      builder: (_) => DestinationControlEditor(
        changes: store,
        accessEpoch: () => store.controlAccessEpoch,
        isCurrent: store.routingControlIsCurrent,
        apply: store.setRoutingControl,
        control: control,
      ),
    );
  }

  Future<void> _confirmClear() async {
    final strip = store.selectedStrip;
    final key = store.operationKey;
    final name = store.selectedName;
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Unpatch $name?',
      message: 'This removes its current source.',
      confirmLabel: 'Unpatch',
    );
    if (confirmed == true && mounted && strip != null) {
      store.clearPatch(strip, operationKey: key);
    }
  }
}

/// What the two sides of [_RouteRow] are.
class _RouteColumns extends StatelessWidget {
  const _RouteColumns();

  @override
  Widget build(BuildContext context) => const Padding(
    padding: EdgeInsets.fromLTRB(
      AppDesign.touchTarget - AppDesign.spaceSm,
      AppDesign.spaceMd,
      AppDesign.iconSize + AppDesign.spaceXs,
      AppDesign.spaceSm,
    ),
    child: Row(
      children: [
        Expanded(
          child: ConsoleText(
            'Destination',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
          ),
        ),
        ConsoleText(
          'Source',
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
        ),
      ],
    ),
  );
}

/// One destination on a phone: its name, and the source it takes.
class _RouteRow extends StatelessWidget {
  final int number;
  final RouteStrip strip;
  final VoidCallback onTap;
  const _RouteRow({
    required this.number,
    required this.strip,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      container: true,
      button: true,
      label: '$number, ${strip.name}',
      value: strip.sourceDetail,
      onTap: onTap,
      excludeSemantics: true,
      child: InkWell(
          onTap: onTap,
          child: SizedBox(
            height: ConsoleSectionRow.heightOf(context),
            child: Row(
              children: [
                SizedBox(
                  width: AppDesign.touchTarget - AppDesign.spaceSm,
                  child: Text(
                    '$number',
                    textAlign: TextAlign.center,
                    style: AppDesign.text(
                      color: p.mutedText,
                      size: AppDesign.caption,
                    ),
                  ),
                ),
                Expanded(
                  child: ConsoleShrink(
                    child: ConsoleText(
                      strip.name,
                      role: ConsoleTextRole.controlLabel,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
                const SizedBox(width: AppDesign.spaceSm),
                Expanded(
                  child: ConsoleShrink(
                    child: ConsoleText(
                      strip.sourceDetail,
                      role: ConsoleTextRole.controlLabel,
                      tone: ConsoleTextTone.muted,
                      textAlign: TextAlign.end,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
                const Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
                const SizedBox(width: AppDesign.spaceXs),
              ],
            ),
          ),
        ),
    );
  }
}

/// Sources that follow each other under one name.
class _SourceGroup {
  /// Null where the only source says it already.
  final String? title;

  /// Of its first source in the whole list.
  final int first;
  final List<RouteSrcTile> tiles;
  const _SourceGroup(this.title, this.first, this.tiles);
}

/// The groups the mixer names, in its order. One group alone needs no name.
List<_SourceGroup> _sourceGroups(
  RoutingStore store,
  List<RouteSrcTile> sources,
) {
  final groups = <_SourceGroup>[];
  for (var from = 0; from < sources.length;) {
    final key = sources[from].group;
    var end = from + 1;
    while (end < sources.length && sources[end].group == key) {
      end++;
    }
    final title = store.groupLabel(key);
    if (end - from == 1 && sources[from].label == title) {
      if (groups.isNotEmpty && groups.last.title == null) {
        groups.last.tiles.add(sources[from]);
      } else {
        groups.add(_SourceGroup(null, from, [sources[from]]));
      }
    } else {
      groups.add(_SourceGroup(title, from, sources.sublist(from, end)));
    }
    from = end;
  }
  return groups.length == 1 ? [_SourceGroup(null, 0, sources)] : groups;
}

bool _sameSource(RouteSrcTile? a, RouteSrcTile b) =>
    a?.group == b.group && a?.index == b.index;
