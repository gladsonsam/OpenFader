import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_monitor.dart';

/// Smallest tile width: fits a short name on one line. The column count
/// follows from the allocated width.
const _tileMinWidth = AppDesign.touchTarget * 2;

/// Tile heights: number, name and mixer source, or number and name only.
const _tileSourceHeight = AppDesign.compactSettingsRowHeight;
const _tileNameHeight = AppDesign.touchTarget + AppDesign.spaceSm;
const _dimmedOpacity = .35;
const _editorWidth = 360.0;
const _peakFloorDb = -60.0;

/// Why input names cannot be changed now, or null.
String? _namesReason(RecorderStore store) {
  final s = store.state;
  if (!store.connected) return 'Reconnect the recorder computer first.';
  if (s['available'] != true) return 'The recorder is unavailable.';
  if (s['transport'] != 'stopped') return 'Stop recording or playback first.';
  if (s['input_mode'] != 'live') return 'Return to live inputs first.';
  if (store.pending) return 'Wait for the current operation.';
  return null;
}

Map<String, dynamic>? _selectedDevice(RecorderStore store) {
  final selected = store.state['selected_device_id'];
  final device = store.devices.where((d) => d['id'] == selected).firstOrNull;
  return device == null ? null : Map<String, dynamic>.of(device);
}

/// The recorded track name of input [i]: the custom name when one is saved for
/// every input, else the automatic name, else a plain number.
String _nameAt(Map state, int count, int i) {
  final custom = state['capture_channel_names'];
  if (state['capture_names_automatic'] != true &&
      custom is List &&
      custom.length == count &&
      i < custom.length &&
      custom[i] is String &&
      (custom[i] as String).trim().isNotEmpty) {
    return custom[i] as String;
  }
  final auto = state['channel_names'];
  if (auto is List &&
      i < auto.length &&
      auto[i] is String &&
      (auto[i] as String).trim().isNotEmpty) {
    return auto[i] as String;
  }
  // Same placeholder as the timeline, so saving one name keeps the others.
  return 'Channel ${i + 1}';
}

String? _sourceAt(Map state, int count, int i) {
  final sources = state['capture_source_names'];
  if (sources is! List || sources.length != count || i >= sources.length) {
    return null;
  }
  final source = sources[i];
  return source is String && source.trim().isNotEmpty ? source : null;
}

String? _validateNames(List<String> names) {
  final empty = names.indexWhere((name) => name.isEmpty);
  if (empty >= 0) return 'Input ${empty + 1} needs a name.';
  if (names.any(
    (name) =>
        name.runes.length > 120 ||
        utf8.encode(name).length > 512 ||
        name.runes.any((c) => c < 32 || c >= 127 && c <= 159),
  )) {
    return 'Use up to 120 characters, without control characters.';
  }
  return null;
}

bool _sameDevice(RecorderStore store, Map<String, dynamic> snapshot) {
  final device = store.devices
      .where((d) => d['id'] == snapshot['id'])
      .firstOrNull;
  return device != null &&
      [
        'id',
        'input_channels',
        'output_channels',
        'sample_rate',
      ].every((key) => device[key] == snapshot[key]) &&
      store.state['selected_device_id'] == snapshot['id'] &&
      store.state['transport'] == 'stopped' &&
      store.state['input_mode'] == 'live';
}

/// Saves the whole names list. Returns an error message, or null once the
/// recorder confirms the names.
Future<String?> _saveNames(
  RecorderStore store,
  Map<String, dynamic> snapshot,
  List<String> names,
) async {
  if (names.isEmpty ||
      names.length != recorderChannelCount(snapshot['input_channels']) ||
      !_sameDevice(store, snapshot)) {
    return 'The interface changed. Close and open the input again.';
  }
  final invalid = _validateNames(names);
  if (invalid != null) return invalid;
  await store.command('set_capture_channel_names', {
    'device_id': snapshot['id'],
    'channel_names': names,
  });
  if (store.error != null) return store.error;
  final saved = store.state['capture_channel_names'];
  if (saved is! List ||
      saved.length != names.length ||
      List.generate(
        names.length,
        (i) => saved[i] == names[i],
      ).contains(false)) {
    return 'The recorder did not confirm these names. Try saving again.';
  }
  return null;
}

Future<String?> _saveAutoNames(
  RecorderStore store,
  Map<String, dynamic> snapshot,
) async {
  if (!_sameDevice(store, snapshot)) {
    return 'The interface changed. Try again.';
  }
  await store.command('set_capture_channel_names', {
    'device_id': snapshot['id'],
    'auto': true,
  });
  if (store.error != null) return store.error;
  return store.state['capture_names_automatic'] == true
      ? null
      : 'The recorder did not confirm automatic names. Try again.';
}

/// Inputs tab: one tile per interface input. Tap or drag across tiles to
/// monitor them; long-press or right-click a tile to rename it and set its
/// monitor gain and pan.
class RecorderInputsTab extends StatefulWidget {
  const RecorderInputsTab({super.key, required this.monitor});

  final RecorderMonitorController monitor;

  @override
  State<RecorderInputsTab> createState() => _RecorderInputsTabState();
}

class _RecorderInputsTabState extends State<RecorderInputsTab> {
  final _find = TextEditingController();
  bool _finding = false;
  bool _busy = false;
  String? _error;

  RecorderMonitorController get monitor => widget.monitor;
  RecorderStore get store => monitor.store;

  @override
  void initState() {
    super.initState();
    // Levels run only while this grid is on screen.
    store.setInputMeter(true);
  }

  @override
  void didUpdateWidget(covariant RecorderInputsTab oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.monitor.store != store) {
      oldWidget.monitor.store.setInputMeter(false);
      store.setInputMeter(true);
    }
  }

  @override
  void dispose() {
    store.setInputMeter(false);
    _find.dispose();
    super.dispose();
  }

  Future<void> _useAutoNames() async {
    final device = _selectedDevice(store);
    if (device == null || _busy) return;
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Automatic names',
      message: 'Replace the custom input names with names from the mixer?',
      confirmLabel: 'Replace',
    );
    if (!confirmed || !mounted) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final error = await _saveAutoNames(store, device);
    if (!mounted) return;
    setState(() {
      _busy = false;
      _error = error;
    });
  }

  void _setAll(bool value, int count) {
    monitor.setMonitored(List.generate(count, (i) => i), value);
    monitor.apply();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: monitor,
    builder: (context, _) {
      final state = store.state;
      final count = monitor.inputCount;
      final hasDevice = state['selected_device_id'] != null;
      if (!hasDevice || count == 0) {
        return ConsoleStatus(
          icon: Icons.usb_off,
          label: hasDevice ? 'No inputs' : 'No interface selected',
          framed: false,
        );
      }
      final monitorReason = monitor.editReason;
      final namesReason = _namesReason(store);
      final automatic = state['capture_names_automatic'] == true;
      final autoReason = state['channel_names_reason'];
      final monitored = monitor.monitoredCount;
      final notices = [?_error, ...monitor.notices];
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: Align(
              alignment: Alignment.topCenter,
              child: ConsoleSections(
                children: [
                  ConsoleSectionRow(
                    children: [
                      Expanded(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: AppDesign.spaceMd,
                          ),
                          child: _finding
                              ? CallbackShortcuts(
                                  // Escape ends the search instead of closing the panel.
                                  bindings: {
                                    const SingleActivator(
                                      LogicalKeyboardKey.escape,
                                    ): () => setState(() {
                                      _finding = false;
                                      _find.clear();
                                    }),
                                  },
                                  child: TextField(
                                    controller: _find,
                                    autofocus: true,
                                    style: TextStyle(
                                      color: ConsolePalette.of(context).text,
                                    ),
                                    textAlignVertical: TextAlignVertical.center,
                                    decoration: const InputDecoration(
                                      isDense: true,
                                      filled: false,
                                      border: InputBorder.none,
                                      enabledBorder: InputBorder.none,
                                      focusedBorder: InputBorder.none,
                                      hintText: 'Number or name',
                                    ),
                                    onChanged: (_) => setState(() {}),
                                  ),
                                )
                              : Row(
                                  spacing: AppDesign.spaceXs,
                                  children: [
                                    ConsoleText(
                                      monitor.hostCanMonitor
                                          ? '$monitored'
                                          : '$count',
                                      weight: FontWeight.w600,
                                      maxLines: 1,
                                    ),
                                    Flexible(
                                      child: ConsoleText(
                                        monitor.hostCanMonitor
                                            ? 'of $count monitored'
                                            : count == 1
                                            ? 'input'
                                            : 'inputs',
                                        tone: ConsoleTextTone.muted,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                    ),
                                  ],
                                ),
                        ),
                      ),
                      if (monitor.supported) ...[
                        ConsoleIconButton(
                          label: monitorReason == null
                              ? 'Monitor all inputs'
                              : 'Monitor all inputs. $monitorReason',
                          onPressed: monitorReason == null && monitored < count
                              ? () => _setAll(true, count)
                              : null,
                          child: const Icon(Icons.select_all),
                        ),
                        ConsoleIconButton(
                          label: monitorReason == null
                              ? 'Monitor no inputs'
                              : 'Monitor no inputs. $monitorReason',
                          onPressed: monitorReason == null && monitored > 0
                              ? () => _setAll(false, count)
                              : null,
                          child: const Icon(Icons.deselect),
                        ),
                      ],
                      ConsoleIconButton(
                        label: automatic
                            ? 'Automatic names are on'
                            : namesReason ??
                                  (autoReason is String
                                      ? 'Use automatic names. $autoReason'
                                      : 'Use automatic names'),
                        selected: automatic,
                        onPressed: namesReason == null && !automatic && !_busy
                            ? _useAutoNames
                            : null,
                        child: const Icon(Icons.link),
                      ),
                      ConsoleIconButton(
                        label: _finding ? 'Close find' : 'Find input',
                        selected: _finding,
                        onPressed: () => setState(() {
                          _finding = !_finding;
                          _find.clear();
                        }),
                        child: Icon(_finding ? Icons.search_off : Icons.search),
                      ),
                    ],
                  ),
                  for (final notice in notices)
                    Padding(
                      padding: AppDesign.controlPadding,
                      child: RecorderNotice(notice),
                    ),
                  if (monitor.needsReview) ...[
                    const Padding(
                      padding: AppDesign.controlPadding,
                      child: RecorderNotice(
                        'Input count changed. Review monitors.',
                      ),
                    ),
                    ConsoleKey(
                      label: 'Save',
                      section: true,
                      onPressed: monitorReason == null ? monitor.apply : null,
                      unavailableReason: monitorReason,
                    ),
                  ],
                  Flexible(
                    child: SingleChildScrollView(
                      child: _InputGrid(
                        monitor: monitor,
                        query: _finding ? _find.text.trim().toLowerCase() : '',
                        namesBusy: _busy,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
          _HintRow(
            reason: store.connected && monitor.supported ? monitorReason : null,
            canMonitor: monitorReason == null,
          ),
        ],
      );
    },
  );
}

/// Fixed footer: why monitoring is unavailable on the left, gestures on the
/// right. Gestures drop first when the row is narrow.
class _HintRow extends StatelessWidget {
  const _HintRow({required this.reason, required this.canMonitor});

  final String? reason;
  final bool canMonitor;

  @override
  Widget build(BuildContext context) {
    final hints = canMonitor
        ? const [
            (Icons.touch_app_outlined, 'Tap: monitor'),
            (Icons.swipe_right_outlined, 'Drag: paint'),
            (Icons.more_horiz, 'Hold: edit'),
          ]
        : const [(Icons.touch_app_outlined, 'Tap: edit')];
    final p = ConsolePalette.of(context);
    return SizedBox(
      height: AppDesign.touchTarget / 2,
      child: LayoutBuilder(
        builder: (context, box) {
          final showHints = box.maxWidth >= AppDesign.narrowBreakpoint;
          return Row(
            spacing: AppDesign.spaceLg,
            children: [
              if (reason != null)
                Expanded(
                  child: Semantics(
                    liveRegion: true,
                    child: Row(
                      spacing: AppDesign.spaceXs,
                      children: [
                        Icon(
                          Icons.info_outline,
                          size: AppDesign.body,
                          color: p.mutedText,
                        ),
                        Flexible(
                          child: ConsoleText(
                            reason!,
                            role: ConsoleTextRole.caption,
                            tone: ConsoleTextTone.muted,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ],
                    ),
                  ),
                )
              else
                const Spacer(),
              if (showHints)
                for (final (icon, label) in hints)
                  ExcludeSemantics(
                    child: Row(
                      spacing: AppDesign.spaceXs,
                      children: [
                        Icon(icon, size: AppDesign.body, color: p.textSubtle),
                        ConsoleText(
                          label,
                          role: ConsoleTextRole.caption,
                          tone: ConsoleTextTone.subtle,
                          maxLines: 1,
                        ),
                      ],
                    ),
                  ),
            ],
          );
        },
      ),
    );
  }
}

class _InputGrid extends StatefulWidget {
  const _InputGrid({
    required this.monitor,
    required this.query,
    required this.namesBusy,
  });

  final RecorderMonitorController monitor;
  final String query;
  final bool namesBusy;

  @override
  State<_InputGrid> createState() => _InputGridState();
}

class _InputGridState extends State<_InputGrid> {
  /// The hairline between two tiles.
  static const _gap = 1.0;

  double _tileWidth = _tileMinWidth;
  double _tileHeight = _tileNameHeight;
  int _columns = 1;

  // State of one paint stroke across tiles.
  bool? _paintValue;
  Offset? _lastPoint;
  bool _paintChanged = false;

  RecorderMonitorController get monitor => widget.monitor;
  RecorderStore get store => monitor.store;

  int? _hit(Offset point) {
    final stepX = _tileWidth + _gap;
    final stepY = _tileHeight + _gap;
    if (point.dx < 0 || point.dy < 0) return null;
    final col = (point.dx / stepX).floor();
    final row = (point.dy / stepY).floor();
    if (col >= _columns ||
        point.dx - col * stepX > _tileWidth ||
        point.dy - row * stepY > _tileHeight) {
      return null;
    }
    final index = row * _columns + col;
    return index < monitor.inputCount ? index : null;
  }

  Rect _rect(int index) {
    final col = index % _columns;
    final row = index ~/ _columns;
    return Rect.fromLTWH(
      col * (_tileWidth + _gap),
      row * (_tileHeight + _gap),
      _tileWidth,
      _tileHeight,
    );
  }

  void _toggle(int index) {
    if (monitor.editReason != null) {
      _openEditor(index);
      return;
    }
    monitor.setMonitored([index], !monitor.isMonitored(index));
    monitor.apply();
  }

  void _paintAt(Offset point) {
    final index = _hit(point);
    final value = _paintValue;
    if (index == null || value == null) return;
    if (monitor.isMonitored(index) != value) {
      monitor.setMonitored([index], value);
      _paintChanged = true;
    }
  }

  void _paintStart(Offset point) {
    _paintChanged = false;
    _paintValue = null;
    final index = _hit(point);
    if (index == null || monitor.editReason != null) return;
    _paintValue = !monitor.isMonitored(index);
    _lastPoint = point;
    _paintAt(point);
  }

  void _paintUpdate(Offset point) {
    final from = _lastPoint;
    if (_paintValue == null || from == null) return;
    // Sample the segment so a fast pointer does not skip tiles.
    final step = math.min(_tileWidth, _tileHeight) / 2;
    final n = math.max(1, ((point - from).distance / step).ceil());
    for (var k = 1; k <= n; k++) {
      _paintAt(Offset.lerp(from, point, k / n)!);
    }
    _lastPoint = point;
  }

  void _paintEnd() {
    final changed = _paintChanged;
    _paintValue = null;
    _lastPoint = null;
    _paintChanged = false;
    if (changed) monitor.apply();
  }

  void _openEditor(int index) {
    final device = _selectedDevice(store);
    if (device == null || index >= monitor.inputCount) return;
    showAnchoredPopover<void>(
      context,
      (_) => _InputEditor(monitor: monitor, index: index, device: device),
      anchorBounds: _rect(index),
      width: _editorWidth,
    );
  }

  void _openEditorAt(Offset point) {
    final index = _hit(point);
    if (index != null) _openEditor(index);
  }

  @override
  Widget build(BuildContext context) {
    final state = store.state;
    final count = monitor.inputCount;
    final canEdit = monitor.editReason == null;
    // Every tile keeps one height; the source line only exists when the
    // interface follows the mixer's USB patch.
    _tileHeight =
        List.generate(
          count,
          (i) => _sourceAt(state, count, i),
        ).any((source) => source != null)
        ? _tileSourceHeight
        : _tileNameHeight;
    return LayoutBuilder(
      builder: (context, box) {
        _columns = math.max(
          1,
          ((box.maxWidth + _gap) / (_tileMinWidth + _gap)).floor(),
        );
        final p = ConsolePalette.of(context);
        _tileWidth = (box.maxWidth - _gap * (_columns - 1)) / _columns;
        final rows = (count / _columns).ceil();
        final grid = ColoredBox(
          color: p.line,
          child: Column(
            spacing: _gap,
            children: [
              for (var r = 0; r < rows; r++)
                Row(
                  spacing: _gap,
                  children: [
                    for (
                      var c = 0;
                      c < _columns && r * _columns + c < count;
                      c++
                    )
                      _tile(context, r * _columns + c, count, canEdit),
                    if ((r + 1) * _columns > count)
                      Expanded(
                        child: ColoredBox(
                          color: p.well,
                          child: SizedBox(height: _tileHeight),
                        ),
                      ),
                  ],
                ),
            ],
          ),
        );
        void paintDrag(DragGestureRecognizer r) => r
          ..dragStartBehavior = DragStartBehavior.down
          ..onStart = ((d) => _paintStart(d.localPosition))
          ..onUpdate = ((d) => _paintUpdate(d.localPosition))
          ..onEnd = ((_) => _paintEnd())
          ..onCancel = _paintEnd;
        return MouseRegion(
          cursor: canEdit ? SystemMouseCursors.click : MouseCursor.defer,
          child: RawGestureDetector(
            behavior: HitTestBehavior.opaque,
            gestures: {
              TapGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<TapGestureRecognizer>(
                    TapGestureRecognizer.new,
                    (r) => r
                      ..onTapUp = ((d) {
                        final i = _hit(d.localPosition);
                        if (i != null) _toggle(i);
                      })
                      ..onSecondaryTapUp = ((d) =>
                          _openEditorAt(d.localPosition)),
                  ),
              LongPressGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<
                    LongPressGestureRecognizer
                  >(
                    LongPressGestureRecognizer.new,
                    (r) =>
                        r
                          ..onLongPressStart = ((d) =>
                              _openEditorAt(d.localPosition)),
                  ),
              // A mouse paints in any direction.
              PanGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<PanGestureRecognizer>(
                    () => PanGestureRecognizer(
                      supportedDevices: {PointerDeviceKind.mouse},
                    ),
                    paintDrag,
                  ),
              // Touch paints on a horizontal drag; vertical drags scroll.
              HorizontalDragGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<
                    HorizontalDragGestureRecognizer
                  >(
                    () => HorizontalDragGestureRecognizer(
                      supportedDevices: {
                        for (final kind in PointerDeviceKind.values)
                          if (kind != PointerDeviceKind.mouse) kind,
                      },
                    ),
                    paintDrag,
                  ),
            },
            child: grid,
          ),
        );
      },
    );
  }

  Widget _tile(
    BuildContext context,
    int index,
    int count,
    bool canEdit,
  ) {
    final state = store.state;
    final name = _nameAt(state, count, index);
    final source = _sourceAt(state, count, index);
    final monitored = monitor.isMonitored(index);
    final query = widget.query;
    final matches =
        query.isEmpty ||
        '${index + 1}' == query ||
        name.toLowerCase().contains(query) ||
        (source?.toLowerCase().contains(query) ?? false);
    return SizedBox(
      width: _tileWidth,
      height: _tileHeight,
      child: ColoredBox(
        color: ConsolePalette.of(context).well,
        child: Opacity(
          opacity: matches ? 1 : _dimmedOpacity,
          child: Semantics(
            container: true,
            button: true,
            selected: monitored,
            label: 'Input ${index + 1}, $name',
            value: [
              if (monitor.hostCanMonitor)
                monitored ? 'Monitored' : 'Not monitored',
              if (source != null) 'Mixer source $source',
            ].join(', '),
            hint: canEdit
                ? 'Tap to toggle monitoring. Long press to edit.'
                : 'Tap to edit.',
            excludeSemantics: true,
            onTap: () => _toggle(index),
            onLongPress: () => _openEditor(index),
            child: Tooltip(
              message: source == null
                  ? '${index + 1}, $name'
                  : '${index + 1}, $name\nMixer source: $source',
              triggerMode: TooltipTriggerMode.manual,
              child: _InputTile(
                number: index + 1,
                name: name,
                source: source,
                monitored: monitored,
                store: store,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _InputTile extends StatelessWidget {
  const _InputTile({
    required this.number,
    required this.name,
    required this.source,
    required this.monitored,
    required this.store,
  });

  final int number;
  final String name;
  final String? source;
  final bool monitored;
  final RecorderStore store;

  /// The level of this input on the scale, from 0 to 1.
  double get _level {
    final peaks = store.state['live_peaks'];
    final peak = peaks is List && number <= peaks.length
        ? peaks[number - 1]
        : null;
    if (peak is! num || peak <= 0) return 0;
    final db = (20 * math.log(peak) / math.ln10).clamp(_peakFloorDb, 0.0);
    return ((db - _peakFloorDb) / -_peakFloorDb).clamp(0.0, 1.0);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return ColoredBox(
      color: monitored ? p.recorderOlive : p.well,
      child: Stack(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(
              AppDesign.spaceMd,
              AppDesign.spaceXs,
              AppDesign.spaceXs,
              AppDesign.spaceXs + AppDesign.valueBarHeight,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: ConsoleText(
                        '$number',
                        role: ConsoleTextRole.caption,
                        weight: FontWeight.w700,
                        tone: monitored
                            ? ConsoleTextTone.accent
                            : ConsoleTextTone.muted,
                        maxLines: 1,
                      ),
                    ),
                    if (monitored)
                      Icon(
                        Icons.headphones,
                        size: AppDesign.smallLabel,
                        color: p.accent,
                      ),
                  ],
                ),
                ConsoleText(
                  name,
                  role: ConsoleTextRole.smallLabel,
                  weight: FontWeight.w600,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                if (source != null)
                  ConsoleText(
                    source!,
                    role: ConsoleTextRole.minor,
                    tone: ConsoleTextTone.subtle,
                    weight: FontWeight.w600,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
          ),
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            height: AppDesign.valueBarHeight,
            child: ColoredBox(
              color: p.groove(p.arrangementGrid),
              child: Align(
                alignment: Alignment.centerLeft,
                child: ListenableBuilder(
                  listenable: store.live,
                  builder: (context, bar) => FractionallySizedBox(
                    widthFactor: _level,
                    heightFactor: 1,
                    child: bar,
                  ),
                  child: ColoredBox(color: p.meter),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Anchored editor for one input: track name, mixer name, monitor, gain, pan.
class _InputEditor extends StatefulWidget {
  const _InputEditor({
    required this.monitor,
    required this.index,
    required this.device,
  });

  final RecorderMonitorController monitor;
  final int index;

  /// The interface as it was when the editor opened.
  final Map<String, dynamic> device;

  @override
  State<_InputEditor> createState() => _InputEditorState();
}

class _InputEditorState extends State<_InputEditor> {
  late final TextEditingController _name;
  late final String _initial;
  bool _saving = false;
  String? _error;

  RecorderMonitorController get monitor => widget.monitor;
  RecorderStore get store => monitor.store;

  @override
  void initState() {
    super.initState();
    _initial = _nameAt(store.state, monitor.inputCount, widget.index);
    _name = TextEditingController(text: _initial);
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    if (_saving) return;
    final name = _name.text.trim();
    if (name == _initial) {
      Navigator.pop(context);
      return;
    }
    final count = monitor.inputCount;
    final names = [
      for (var i = 0; i < count; i++)
        i == widget.index ? name : _nameAt(store.state, count, i),
    ];
    setState(() {
      _saving = true;
      _error = null;
    });
    final error = await _saveNames(store, widget.device, names);
    if (!mounted) return;
    if (error == null) {
      Navigator.pop(context);
      return;
    }
    setState(() {
      _saving = false;
      _error = error;
    });
  }

  Future<void> _chooseMixerName(BuildContext anchor) async {
    final entries =
        store.channelNames.entries
            .where((e) => e.value.trim().isNotEmpty)
            .toList()
          ..sort((a, b) => a.key.compareTo(b.key));
    final name = await showAnchoredMenu<String>(anchor, [
      for (final e in entries)
        PopupMenuItem<String>(
          value: e.value,
          child: ConsoleText(
            '${e.key + 1}, ${e.value}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (!mounted || name == null) return;
    _name.text = name;
    await _save();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([store, monitor]),
    builder: (context, _) {
      final index = widget.index;
      if (index >= monitor.inputCount) {
        return const Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleText('Input unavailable'),
        );
      }
      final namesReason = _namesReason(store);
      final monitorReason = monitor.editReason;
      final monitored = monitor.isMonitored(index);
      final hasMixerNames = store.channelNames.values.any(
        (name) => name.trim().isNotEmpty,
      );
      final nameLocked = namesReason != null || _saving;
      final reasons = {?namesReason, if (monitor.supported) ?monitorReason};
      return SingleChildScrollView(
        padding: AppDesign.panelPadding,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceSm,
          children: [
            ConsoleText(
              'Input ${index + 1}',
              role: ConsoleTextRole.rowLabel,
              weight: FontWeight.w600,
              maxLines: 1,
            ),
            Row(
              spacing: AppDesign.spaceXs,
              children: [
                Expanded(
                  child: Semantics(
                    textField: true,
                    label: 'Track name for input ${index + 1}',
                    hint: namesReason,
                    child: TextField(
                      controller: _name,
                      enabled: !nameLocked,
                      textInputAction: TextInputAction.done,
                      style: TextStyle(color: ConsolePalette.of(context).text),
                      decoration: const InputDecoration(
                        isDense: true,
                        hintText: 'Track name',
                      ),
                      onSubmitted: (_) => _save(),
                    ),
                  ),
                ),
                ConsoleIconButton(
                  label: namesReason ?? 'Save name',
                  onPressed: nameLocked ? null : _save,
                  child: const Icon(Icons.check),
                ),
                if (hasMixerNames)
                  Builder(
                    builder: (anchor) => ConsoleIconButton(
                      label: namesReason ?? 'Use mixer name',
                      onPressed: nameLocked
                          ? null
                          : () => _chooseMixerName(anchor),
                      child: const Icon(Icons.account_tree_outlined),
                    ),
                  ),
              ],
            ),
            ConsoleFeedback(message: _error),
            if (monitor.supported)
              Row(
                children: [
                  const Expanded(child: ConsoleText('Monitor')),
                  Semantics(
                    hint: monitorReason,
                    child: Tooltip(
                      message: monitorReason ?? '',
                      child: ConsoleToggle(
                        label: 'Monitor input ${index + 1}',
                        value: monitored,
                        onChanged: monitorReason == null
                            ? (value) {
                                monitor.setMonitored([index], value);
                                monitor.apply();
                              }
                            : null,
                      ),
                    ),
                  ),
                ],
              ),
            if (monitored && monitor.supported) ...[
              MonitorDbSlider(
                label: 'Gain',
                value: monitor.gainDb(index),
                enabled: monitorReason == null,
                onChanged: (value) => monitor.setGainDb(index, value),
                onChangeEnd: (_) => monitor.apply(),
              ),
              MonitorPanSlider(
                value: monitor.pan(index),
                enabled: monitorReason == null,
                onChanged: (value) => monitor.setPan(index, value),
                onChangeEnd: (_) => monitor.apply(),
              ),
            ],
            for (final reason in reasons)
              ConsoleText(
                reason,
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
          ],
        ),
      );
    },
  );
}
