// Patch matrix: previews stay local; confirmed edits use the injected store.
// The store retains provider identity, access and stale-operation guards.
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import '../core/routing_store.dart';
import '../core/destination_controls.dart';
import '../widgets/destination_control_editor.dart';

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

  static const double _labelWidth = 168, _cell = 56, _row = 56;
  final _matrixKey = GlobalKey();
  RouteStrip? _previewStrip;
  RouteSrcTile? _previewSource;
  String? _previewTarget;
  RouteStrip? _pickedStrip;
  RouteSrcTile? _pickedSource;
  String? _pickedTarget;
  (int, int)? _dragStart;
  List<(int, RouteSrcTile)> _dragPending = [];
  bool _confirming = false;
  bool _pickingSource = false;
  RoutingStore get store => widget.store;

  Offset? _popupPoint;

  Future<T?> _showRoutePopover<T>(
    WidgetBuilder builder, {
    double width = AppDesign.dialogMaxWidth,
  }) {
    final box = context.findRenderObject() as RenderBox?;
    final focused = FocusManager.instance.primaryFocus?.context;
    if (_popupPoint == null && focused != null && focused.mounted) {
      return showAnchoredPopover<T>(focused, builder, width: width);
    }
    final point = box != null && _popupPoint != null
        ? box.globalToLocal(_popupPoint!)
        : Offset.zero;
    return showAnchoredPopover<T>(
      context,
      builder,
      anchorBounds: Rect.fromLTWH(point.dx, point.dy, 0, 0),
      width: width,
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
    final row = (point.dy / _row).floor();
    final sources = store.allSrcTiles;
    final strips = store.strips;
    if (point.dx < _labelWidth ||
        row < 0 ||
        row >= strips.length ||
        column < 0 ||
        column >= sources.length) {
      setState(() {
        _previewStrip = null;
        _previewSource = null;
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
    setState(() {
      _pickedStrip = strip;
      _pickedSource = source;
      _pickedTarget = store.target;
    });
    store.selectStrip(strip.strip);
    final tile = store.allSrcTiles
        .where((t) => t.group == source.group && t.index == source.index)
        .firstOrNull;
    if (tile == null || !store.canPatch) {
      if (mounted) {
        _report('This destination is unavailable or protected.');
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
          padding: const EdgeInsets.fromLTRB(24, 8, 24, 24),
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
                    '${tile.mode ? 'Input mode,' : 'Route'} ${strip.name}',
                    style: Theme.of(context).textTheme.titleLarge,
                  ),
                  const SizedBox(height: AppDesign.spaceLg),
                  Text('Current${tile.mode ? ' mode' : ''}: ${strip.src}'),
                  const SizedBox(height: AppDesign.spaceSm),
                  Text(
                    '${tile.mode ? 'New mode' : 'New source'}: ${tile.label}',
                    style: const TextStyle(fontWeight: FontWeight.w700),
                  ),
                  const SizedBox(height: AppDesign.spaceLg),
                  if (!valid)
                    const Text(
                      'Routing changed. Close and select the route again.',
                    ),
                  ConsoleButton(
                    variant: ConsoleButtonVariant.primary,
                    size: ConsoleButtonSize.regular,
                    onPressed: valid
                        ? () {
                            store.patch(tile);
                            Navigator.pop(sheetContext);
                          }
                        : null,
                    label: tile.mode ? 'Confirm mode' : 'Confirm route',
                  ),
                  ConsoleButton(
                    variant: ConsoleButtonVariant.quiet,
                    size: ConsoleButtonSize.regular,
                    onPressed: () => Navigator.pop(sheetContext),
                    label: 'Cancel',
                  ),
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

  Widget _targetSelector() {
    return LayoutBuilder(
      builder: (context, constraints) {
        final compact =
            MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint;
        final tabStyle = Theme.of(context).textTheme.labelLarge
            ?.copyWith(fontSize: compact ? 13 : 14);
        var minimum = compact ? 80.0 : 96.0;
        for (final target in store.targets) {
          final text = TextPainter(
            text: TextSpan(text: target.label, style: tabStyle),
            textDirection: Directionality.of(context),
          )..layout();
          final needed = text.width + (compact ? 24 : 32);
          if (needed > minimum) minimum = needed;
        }
        final width =
            (minimum * store.targets.length +
                    8 *
                        (store.targets.length - 1).clamp(
                          0,
                          store.targets.length,
                        ))
                .clamp(constraints.maxWidth, double.infinity);
        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: SizedBox(
            width: width,
            child: ConsoleTabStrip<String>(
              tabs: [for (final t in store.targets) (t.key, t.label)],
              selected: store.target,
              onSelected: (key) {
                setState(() {
                  _previewStrip = null;
                  _previewSource = null;
                  _pickedStrip = null;
                  _pickedSource = null;
                  _dragStart = null;
                  _dragPending = [];
                });
                store.selectTarget(key);
              },
            ),
          ),
        );
      },
    );
  }

  Widget _modeRows() {
    final p = ConsolePalette.of(context);
    final sources = store.allSrcTiles;
    Widget name(String text) => Expanded(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
    );
    return Column(
      children: [
        Padding(
          padding: AppDesign.pagePadding,
          child: Row(
            spacing: 8,
            children: [
              Expanded(child: _targetSelector()),
              _mapButton(),
            ],
          ),
        ),
        Container(
          height: 48,
          color: p.well,
          child: Row(
            children: [
              name('Active input'),
              for (final source in sources)
                Expanded(
                  child: Center(
                    child: Text(
                      source.label,
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                  ),
                ),
            ],
          ),
        ),
        Expanded(
          child: ListView.separated(
            itemCount: store.strips.length,
            separatorBuilder: (_, _) => Divider(height: 1, color: p.tileBorder),
            itemBuilder: (context, i) {
              final strip = store.strips[i];
              return SizedBox(
                height: 56,
                child: Row(
                  children: [
                    name(strip.name),
                    for (final source in sources)
                      Expanded(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6,
                            vertical: 4,
                          ),
                          child: Semantics(
                            selected: strip.src == source.label,
                            label: '${strip.name}: ${source.label}',
                            child: ConsoleButton(
                              selected: strip.src == source.label,
                              accent: p.accent,
                              icon: strip.src == source.label
                                  ? Icons.check
                                  : null,
                              onPressed: () => _choose(strip, source),
                              label: source.label,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          ),
        ),
      ],
    );
  }

  Widget _mapButton() => Builder(
    builder: (anchor) {
      final action = store.strips.isEmpty || store.allSrcTiles.isEmpty
          ? null
          : () => _quickMap(anchor);
      if (MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint) {
        return ConsoleButton(
          variant: ConsoleButtonVariant.quiet,
          onPressed: action,
          label: 'Map',
        );
      }
      return ConsoleButton(
        variant: ConsoleButtonVariant.quiet,
        onPressed: action,
        icon: Icons.alt_route,
        label: 'Map',
      );
    },
  );

  Future<void> _quickMap(BuildContext anchor) async {
    final target = store.target;
    if (store.isModeSelector) {
      final source = await showAnchoredMenu<RouteSrcTile>(anchor, [
        for (final source in store.allSrcTiles)
          PopupMenuItem(
            height: 52,
            value: source,
            child: Text('All ${source.label}'),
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
        ? sources.indexWhere(
            (s) =>
                s.group == _pickedSource?.group &&
                s.index == _pickedSource?.index,
          )
        : 0;
    if (firstRow < 0 || firstColumn < 0) return;
    final count = (strips.length - firstRow) < (sources.length - firstColumn)
        ? strips.length - firstRow
        : sources.length - firstColumn;
    await _reviewMappings([
      for (var i = 0; i < count; i++)
        (
          strips[firstRow + i].strip,
          sources[firstColumn + (mode == 'reverse' ? count - 1 - i : i)],
        ),
    ]);
  }

  Future<void> _reviewMappings(List<(int, RouteSrcTile)> mappings) async {
    final plan = store.planMappings(mappings);
    if (plan == null || plan.isEmpty) {
      _report(
        plan == null
            ? 'Cannot map this range: a destination is protected or unavailable.'
            : 'These routes already match.',
      );
      return;
    }
    _confirming = true;
    final target = store.target;
    await _showRoutePopover<void>(
      (sheetContext) => SizedBox(
        height: AppDesign.touchTarget * 10,
        child: SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: ListenableBuilder(
              listenable: store,
              builder: (context, _) {
                final valid =
                    store.target == target && store.planIsCurrent(plan);
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Text(
                      'Review ${plan.length} change${plan.length == 1 ? '' : 's'}',
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                    const SizedBox(height: AppDesign.spaceMd),
                    Expanded(
                      child: ListView.builder(
                        itemCount: plan.length,
                        itemBuilder: (context, i) {
                          final change = plan[i];
                          return ListTile(
                            contentPadding: EdgeInsets.zero,
                            title: Text(change.destination.name),
                            subtitle: Text(
                              '${change.destination.src} to ${change.source.label}',
                            ),
                          );
                        },
                      ),
                    ),
                    if (!valid)
                      const Text(
                        'Routing changed. Close and review a fresh mapping.',
                      ),
                    ConsoleButton(
                      variant: ConsoleButtonVariant.primary,
                      size: ConsoleButtonSize.regular,
                      label: 'Apply ${plan.length} changes',
                      onPressed: valid
                          ? () {
                              final sent = store.applyPlan(plan);
                              Navigator.pop(sheetContext);
                              if (sent) {
                                _report('${plan.length} routing changes sent');
                              }
                            }
                          : null,
                    ),
                    ConsoleButton(
                      variant: ConsoleButtonVariant.quiet,
                      size: ConsoleButtonSize.regular,
                      onPressed: () => Navigator.pop(sheetContext),
                      label: 'Cancel',
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
    if (mounted) setState(() => _confirming = false);
  }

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
    final p = ConsolePalette.of(context);
    return Column(
      children: [
        Padding(
          padding: AppDesign.pagePadding,
          child: Row(
            spacing: 8,
            children: [
              Expanded(child: _targetSelector()),
              _mapButton(),
            ],
          ),
        ),
        Expanded(
          child: store.strips.isEmpty
              ? const ConsoleStatus(
                  label: 'Loading destinations',
                  loading: true,
                )
              : ListView.separated(
                  padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
                  itemCount: store.strips.length,
                  separatorBuilder: (_, _) =>
                      Divider(height: 1, color: p.tileBorder),
                  itemBuilder: (context, index) {
                    final strip = store.strips[index];
                    return ListTile(
                      minTileHeight: 72,
                      contentPadding: const EdgeInsets.symmetric(horizontal: 8),
                      leading: SizedBox(
                        width: 28,
                        child: Center(
                          child: Text(
                            '${index + 1}',
                            style: TextStyle(
                              color: p.mutedText,
                              fontSize: AppDesign.caption,
                            ),
                          ),
                        ),
                      ),
                      title: Text(
                        strip.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          fontSize: AppDesign.controlLabel,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      subtitle: Padding(
                        padding: const EdgeInsets.only(top: 4),
                        child: Text(
                          strip.src,
                          style: TextStyle(
                            color: p.accent,
                            fontSize: AppDesign.smallLabel,
                          ),
                        ),
                      ),
                      trailing: Icon(Icons.chevron_right, color: p.mutedText),
                      onTap: () => _pickSource(strip),
                    );
                  },
                ),
        ),
      ],
    );
  }

  Future<void> _pickSource(RouteStrip strip) async {
    if (_pickingSource || _confirming) return;
    _pickingSource = true;
    store.selectStrip(strip.strip);
    final target = store.target;
    final operation = store.operationKey;
    final gridKey = GlobalKey();
    RouteSrcTile? preview;
    final source = await _showRoutePopover<RouteSrcTile>(
      (sheetContext) => SizedBox(
        height: AppDesign.touchTarget * 12,
        child: SafeArea(
          child: StatefulBuilder(
            builder: (context, update) {
              return ListenableBuilder(
                listenable: store,
                builder: (context, _) {
                  final p = ConsolePalette.of(context);
                  final tiles = store.allSrcTiles;
                  final valid =
                      store.target == target &&
                      store.selectedStrip == strip.strip &&
                      store.operationKey == operation &&
                      store.canPatch;
                  void drag(Offset global) {
                    final box =
                        gridKey.currentContext?.findRenderObject()
                            as RenderBox?;
                    if (box == null) return;
                    final point = box.globalToLocal(global);
                    final col = (point.dx / (box.size.width / 4)).floor();
                    final row = (point.dy / 72).floor();
                    final i = row * 4 + col;
                    update(
                      () => preview =
                          point.dx >= 0 &&
                              point.dx < box.size.width &&
                              point.dy >= 0 &&
                              col >= 0 &&
                              col < 4 &&
                              i >= 0 &&
                              i < tiles.length
                          ? tiles[i]
                          : null,
                    );
                  }

                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(20, 0, 12, 12),
                        child: Row(
                          children: [
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    strip.name,
                                    style: Theme.of(context)
                                        .textTheme
                                        .titleLarge,
                                  ),
                                  const SizedBox(height: AppDesign.spaceXs),
                                  Text(
                                    'Current, ${strip.src}',
                                    style: TextStyle(color: p.mutedText),
                                  ),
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
                      if (store.canClear || store.routingControls.isNotEmpty)
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 12),
                          child: ConsoleActionGroup(
                            children: [
                              if (store.canClear)
                                ConsoleButton(
                                  variant: ConsoleButtonVariant.quiet,
                                  onPressed: valid ? _confirmClear : null,
                                  label: 'Unpatch',
                                ),
                              for (final control in store.routingControls)
                                ConsoleButton(
                                  variant: ConsoleButtonVariant.quiet,
                                  label:
                                      '${control.label}: ${control.valueLabel ?? 'Unavailable'}',
                                  onPressed:
                                      valid &&
                                          control.value != null &&
                                          store.routingControlIsCurrent(control)
                                      ? () => showConsoleDialog<void>(
                                          context,
                                          barrierDismissible: false,
                                          builder: (_) =>
                                              DestinationControlEditor(
                                                changes: store,
                                                accessEpoch: () =>
                                                    store.controlAccessEpoch,
                                                isCurrent: store
                                                    .routingControlIsCurrent,
                                                apply: store.setRoutingControl,
                                                control: control,
                                              ),
                                        )
                                      : null,
                                ),
                            ],
                          ),
                        ),
                      const SizedBox(height: AppDesign.spaceMd),
                      if (!valid)
                        const Padding(
                          padding: EdgeInsets.all(16),
                          child: Text(
                            'This destination is unavailable or routing has changed.',
                          ),
                        ),
                      Expanded(
                        child: SingleChildScrollView(
                          padding: const EdgeInsets.symmetric(horizontal: 12),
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
                            child: GridView.builder(
                              key: gridKey,
                              shrinkWrap: true,
                              physics: const NeverScrollableScrollPhysics(),
                              gridDelegate:
                                  const SliverGridDelegateWithFixedCrossAxisCount(
                                    crossAxisCount: 4,
                                    mainAxisExtent: 72,
                                  ),
                              itemCount: tiles.length,
                              itemBuilder: (context, index) {
                                final tile = tiles[index];
                                final active =
                                    preview?.group == tile.group &&
                                    preview?.index == tile.index;
                                return Padding(
                                  padding: const EdgeInsets.all(4),
                                  child: Material(
                                    color: tile.current
                                        ? p.accent
                                        : active
                                        ? p.selected
                                        : p.well,
                                    shape: RoundedRectangleBorder(
                                      borderRadius: AppDesign.radius,
                                      side: BorderSide(
                                        color: active ? p.accent : p.tileBorder,
                                        width: active ? 2 : 1,
                                      ),
                                    ),
                                    child: InkWell(
                                      borderRadius: AppDesign.radius,
                                      onTap: valid && !tile.current
                                          ? () => Navigator.pop(
                                              sheetContext,
                                              tile,
                                            )
                                          : null,
                                      child: Semantics(
                                        label: tile.label,
                                        button: true,
                                        enabled: valid && !tile.current,
                                        selected: tile.current,
                                        child: Center(
                                          child: Row(
                                            mainAxisSize: MainAxisSize.min,
                                            children: [
                                              if (tile.current)
                                                Padding(
                                                  padding:
                                                      const EdgeInsets.only(
                                                        right: 4,
                                                      ),
                                                  child: Icon(
                                                    Icons.check,
                                                    size: 16,
                                                    color: p.onAccent,
                                                  ),
                                                ),
                                              Flexible(
                                                child: Text(
                                                  tile.label,
                                                  textAlign: TextAlign.center,
                                                  maxLines: 2,
                                                  style: TextStyle(
                                                    fontSize:
                                                        AppDesign.smallLabel,
                                                    fontWeight: FontWeight.w600,
                                                    color: tile.current
                                                        ? p.onAccent
                                                        : p.text,
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                );
                              },
                            ),
                          ),
                        ),
                      ),
                      Padding(
                        padding: AppDesign.pagePadding,
                        child: Text(
                          preview == null
                              ? 'Choose a source to preview the change'
                              : '${preview!.label} to ${strip.name}',
                          textAlign: TextAlign.center,
                          style: TextStyle(
                            color: preview == null ? p.mutedText : p.accent,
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
    _pickingSource = false;
    if (!mounted || source == null) return;
    if (store.target != target ||
        store.operationKey != operation ||
        !store.canPatch) {
      return;
    }
    await _choose(strip, source);
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: ConsolePalette.of(context).page,
    body: Focus(
      onKeyEvent: (_, _) {
        _popupPoint = null;
        return KeyEventResult.ignored;
      },
      child: Listener(
        onPointerDown: (event) => _popupPoint = event.position,
        child: SafeArea(
          child: Column(
            children: [
              if (_feedback != null)
                Padding(
                  padding: AppDesign.pagePadding,
                  child: Semantics(liveRegion: true, child: Text(_feedback!)),
                ),
              Expanded(
                child: ListenableBuilder(
                  listenable: store,
                  builder: (context, _) {
                    final p = ConsolePalette.of(context);
                    if (!store.routingSupported) {
                      return const Center(
                        child: Text(
                          'Routing controls are unavailable for this driver.',
                        ),
                      );
                    }
                    if (store.isModeSelector) return _modeRows();
                    if (MediaQuery.sizeOf(context).width <
                        AppDesign.phoneBreakpoint) {
                      return _mobileRoutes();
                    }
                    final strips = store.strips;
                    final sources = store.allSrcTiles;
                    final activeStrip = _previewStrip ?? _pickedStrip;
                    final activeSource = _previewSource ?? _pickedSource;
                    final activeTarget = _previewStrip == null
                        ? _pickedTarget
                        : _previewTarget;
                    final preview =
                        activeTarget == store.target &&
                        strips.any((s) => s.id == activeStrip?.id) &&
                        sources.any(
                          (s) =>
                              s.group == activeSource?.group &&
                              s.index == activeSource?.index,
                        );
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Padding(
                          padding: AppDesign.pagePadding,
                          child: Row(
                            spacing: 8,
                            children: [
                              Expanded(child: _targetSelector()),
                              _mapButton(),
                            ],
                          ),
                        ),
                        Expanded(
                          child: sources.isEmpty || strips.isEmpty
                              ? const ConsoleStatus(
                                  label: 'Loading routing',
                                  loading: true,
                                )
                              : Scrollbar(
                                  child: SingleChildScrollView(
                                    scrollDirection: Axis.horizontal,
                                    child: SizedBox(
                                      width:
                                          _labelWidth + sources.length * _cell,
                                      child: Column(
                                        children: [
                                          Row(
                                            children: [
                                              SizedBox(
                                                width: _labelWidth,
                                                height: 64,
                                                child: Center(
                                                  child: Row(
                                                    mainAxisSize:
                                                        MainAxisSize.min,
                                                    children: [
                                                      Text(
                                                        'DESTINATION',
                                                        style: TextStyle(
                                                          color: p.mutedText,
                                                          fontSize: AppDesign
                                                              .minorText,
                                                        ),
                                                      ),
                                                      Icon(
                                                        Icons.arrow_downward,
                                                        color: p.mutedText,
                                                        size: 12,
                                                      ),
                                                    ],
                                                  ),
                                                ),
                                              ),
                                              for (final source in sources)
                                                Tooltip(
                                                  message: source.label,
                                                  child: Container(
                                                    width: _cell,
                                                    height: 64,
                                                    alignment: Alignment.center,
                                                    padding:
                                                        const EdgeInsets.all(4),
                                                    decoration: BoxDecoration(
                                                      color:
                                                          preview &&
                                                              activeSource
                                                                      ?.group ==
                                                                  source
                                                                      .group &&
                                                              activeSource
                                                                      ?.index ==
                                                                  source.index
                                                          ? p.selected
                                                          : p.well,
                                                      border: Border.all(
                                                        color: p.tileBorder,
                                                      ),
                                                    ),
                                                    child: Text(
                                                      source.label,
                                                      textAlign:
                                                          TextAlign.center,
                                                      maxLines: 3,
                                                      overflow:
                                                          TextOverflow.ellipsis,
                                                      style: const TextStyle(
                                                        fontSize:
                                                            AppDesign.minorText,
                                                        fontWeight:
                                                            FontWeight.w600,
                                                      ),
                                                    ),
                                                  ),
                                                ),
                                            ],
                                          ),
                                          Expanded(
                                            child: SingleChildScrollView(
                                              child: GestureDetector(
                                                onLongPressStart: (d) {
                                                  _dragStart = null;
                                                  _dragPending = [];
                                                  _drag(d.globalPosition);
                                                },
                                                onLongPressMoveUpdate: (d) =>
                                                    _drag(d.globalPosition),
                                                onLongPressCancel: () =>
                                                    setState(() {
                                                      _previewStrip = null;
                                                      _previewSource = null;
                                                      _dragStart = null;
                                                      _dragPending = [];
                                                    }),
                                                onLongPressEnd: (_) =>
                                                    _finishDrag(),
                                                child: Column(
                                                  key: _matrixKey,
                                                  children: [
                                                    for (final strip in strips)
                                                      Row(
                                                        children: [
                                                          _destinationLabel(
                                                            strip,
                                                            preview &&
                                                                activeStrip
                                                                        ?.id ==
                                                                    strip.id,
                                                          ),
                                                          for (final source
                                                              in sources)
                                                            Builder(
                                                              builder: (context) {
                                                                final connected =
                                                                    strip.src ==
                                                                    source
                                                                        .label;
                                                                final rowActive =
                                                                    preview &&
                                                                    activeStrip
                                                                            ?.id ==
                                                                        strip
                                                                            .id;
                                                                final columnActive =
                                                                    preview &&
                                                                    activeSource
                                                                            ?.group ==
                                                                        source
                                                                            .group &&
                                                                    activeSource
                                                                            ?.index ==
                                                                        source
                                                                            .index;
                                                                final planned = _dragPending.any(
                                                                  (m) =>
                                                                      m.$1 ==
                                                                          strip
                                                                              .strip &&
                                                                      m.$2.group ==
                                                                          source
                                                                              .group &&
                                                                      m.$2.index ==
                                                                          source
                                                                              .index,
                                                                );
                                                                final highlighted =
                                                                    rowActive &&
                                                                        columnActive ||
                                                                    planned;
                                                                return MouseRegion(
                                                                  onEnter: (_) =>
                                                                      _preview(
                                                                        strip,
                                                                        source,
                                                                      ),
                                                                  onExit: (_) {
                                                                    if (!_confirming) {
                                                                      setState(() {
                                                                        _previewStrip =
                                                                            null;
                                                                        _previewSource =
                                                                            null;
                                                                      });
                                                                    }
                                                                  },
                                                                  child: Semantics(
                                                                    label:
                                                                        '${source.label} to ${strip.name}',
                                                                    button:
                                                                        true,
                                                                    selected:
                                                                        connected,
                                                                    child: SizedBox(
                                                                      width:
                                                                          _cell,
                                                                      height:
                                                                          _row,
                                                                      child: Padding(
                                                                        padding:
                                                                            const EdgeInsets.all(
                                                                              3,
                                                                            ),
                                                                        child: Material(
                                                                          color:
                                                                              connected
                                                                              ? p.accent
                                                                              : highlighted || rowActive || columnActive
                                                                              ? p.selected
                                                                              : p.well,
                                                                          shape: RoundedRectangleBorder(
                                                                            borderRadius:
                                                                                AppDesign.radius,
                                                                            side: BorderSide(
                                                                              color: highlighted ? p.accent : p.tileBorder,
                                                                              width: highlighted ? 2 : 1,
                                                                            ),
                                                                          ),
                                                                          child: InkWell(
                                                                            borderRadius:
                                                                                AppDesign.radius,
                                                                            onTap: () => _choose(
                                                                              strip,
                                                                              source,
                                                                            ),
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
                                                              },
                                                            ),
                                                        ],
                                                      ),
                                                  ],
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                        ),
                      ],
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    ),
  );

  Widget _destinationLabel(RouteStrip strip, bool active) => SizedBox(
    width: _labelWidth,
    height: _row,
    child: Builder(
      builder: (anchor) => TextButton(
        style: TextButton.styleFrom(
          backgroundColor: active
              ? ConsolePalette.of(context).selected
              : ConsolePalette.of(context).page,
        ),
        onPressed: () => _destinationOptions(anchor, strip),
        child: Align(
          alignment: Alignment.centerLeft,
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(strip.name, maxLines: 1, overflow: TextOverflow.ellipsis),
              Text(
                strip.src,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: AppDesign.minorText,
                  color: ConsolePalette.of(context).mutedText,
                ),
              ),
            ],
          ),
        ),
      ),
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
    final snapshot = List<DestinationControlVm>.of(store.routingControls);
    final choice = await showAnchoredMenu<String>(anchor, [
      if (store.canClear)
        const PopupMenuItem(value: 'clear', height: 48, child: Text('Unpatch')),
      for (final control in snapshot)
        PopupMenuItem(
          value: 'control:${control.id}',
          height: 48,
          enabled:
              control.value != null && store.routingControlIsCurrent(control),
          child: Text(
            '${control.label}: ${control.valueLabel ?? 'Unavailable'}',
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
      final current = store.routingControls
          .where((control) => control.id == id)
          .firstOrNull;
      if (current == null ||
          current.value == null ||
          !store.routingControlIsCurrent(current)) {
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
          control: current,
        ),
      );
    }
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
