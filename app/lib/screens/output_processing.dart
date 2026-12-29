import 'dart:async' show unawaited;
import '../widgets/inline_feedback.dart';
import '../core/control_reset.dart';
import '../ui/console.dart';
import 'dart:math' as math;
import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/output_processing.dart';
import '../core/store.dart' show confirmTimeoutMs;
import '../core/output_geq.dart';
import '../widgets/destination_control_editor.dart';
import '../widgets/output_processor_presets.dart';
import '../widgets/output_geq_bank.dart';
import '../widgets/output_geq_editor.dart';
import '../widgets/key_listen.dart';
import '../widgets/output_level_meter.dart';
import 'output_processing_graph.dart';
import 'channel.dart'
    show ChannelFocus, ChannelStore, ChannelTab, StripProcessorPanel;

/// Output topology and controls come entirely from provider descriptors.
/// No strip-count, provider-name or send-slot assumptions live in this page.
class OutputProcessingPage extends StatefulWidget {
  final OutputProcessingStore store;
  final ChannelStore? stripStore;
  final ValueNotifier<ChannelFocus?>? controlFocus;
  final String? initialSurface;

  /// The part that is asked for. A change of it, or of [asked], opens
  /// [initialSurface].
  final ChannelTab? tab;
  final int asked;

  /// Tells which part was opened here.
  final ValueChanged<ChannelTab>? onTab;

  /// The main output has no page of its own. Its sends and groups are here.
  final bool Function()? withRoutes;
  const OutputProcessingPage({
    super.key,
    required this.store,
    this.stripStore,
    this.controlFocus,
    this.initialSurface,
    this.tab,
    this.asked = 0,
    this.onTab,
    this.withRoutes,
  });

  @override
  State<OutputProcessingPage> createState() => _OutputProcessingPageState();
}

class _OutputProcessingPageState extends State<OutputProcessingPage> {
  late String? _surface = widget.initialSurface;
  bool _modePending = false;

  /// Of a parametric equalizer that the provider describes.
  String? _band;
  OutputEqEdit? _modeEdit;

  static ChannelTab? _tabOf(String? surface) => switch (surface) {
        'output_peq' || 'output_geq' => ChannelTab.eq,
        'output_comp' => ChannelTab.comp,
        'output_controls' => ChannelTab.input,
        _ => null,
      };

  @override
  void didUpdateWidget(OutputProcessingPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((widget.tab != oldWidget.tab || widget.asked != oldWidget.asked) &&
        _tabOf(_surface) != widget.tab) {
      _surface = widget.initialSurface;
    }
  }

  void _selectSurface(String value) {
    widget.controlFocus?.value = null;
    setState(() {
      _surface = value;
    });
    if (_tabOf(value) case final tab?) widget.onTab?.call(tab);
  }

  Future<void> _setMode(BuildContext context, DestinationControlVm captured,
      double value, int accessEpoch) async {
    final store = widget.store;
    final edit = _modeEdit;
    _modeEdit = null;
    if (_modePending || captured.value == value) return;
    if (edit == null ||
        accessEpoch != store.controlAccessEpoch ||
        store.outputProcessingTarget != captured.target ||
        store.outputEqSelector?.control != captured ||
        !store.destinationControlIsCurrent(captured)) {
      InlineFeedbackScope.show(context, 'EQ mode changed. Select again.');
      return;
    }
    final settled = InlineFeedbackScope.clearOnSuccess(context);
    widget.controlFocus?.value = null;
    setState(() => _modePending = true);
    try {
      final error = await edit(value);
      if (context.mounted && store.outputProcessingTarget == captured.target) {
        if (error == null) {
          settled();
        } else {
          InlineFeedbackScope.show(context, error);
        }
      }
    } finally {
      if (mounted) setState(() => _modePending = false);
    }
  }

  /// Which equalizer this output has, for the menu of the equalizer. Nothing
  /// where it cannot be told or changed now.
  List<ConsoleMoreAction> _modeActions(
      BuildContext context, OutputEqSelector? selector) {
    if (selector == null) return const [];
    final mode = selector.control;
    final store = widget.store;
    if (_modePending ||
        selector.active == null ||
        !store.destinationControlIsCurrent(mode)) {
      return const [];
    }
    final access = store.controlAccessEpoch;
    return [
      ConsoleMoreAction(
        'EQ type',
        Icons.swap_horiz,
        semanticLabel: mode.members.length > 1
            ? 'EQ type of ${mode.members.map((m) => store.outputTargets[m] ?? m).join(' and ')}'
            : mode.label,
        (anchor) async {
          _modeEdit = store.captureOutputEqEdit(mode);
          final value = await showAnchoredMenu<double>(anchor, [
            for (final choice in mode.choices)
              CheckedPopupMenuItem(
                  checked: choice.value == mode.value,
                  value: choice.value,
                  child: Text(choice.label))
          ]);
          if (!context.mounted || value == null) {
            _modeEdit = null;
            return;
          }
          await _setMode(context, mode, value, access);
        },
      ),
    ];
  }

  /// The first row: which output this is, and its level.
  Widget _head() {
    final store = widget.store;
    final targets = store.outputTargets;
    final target = store.outputProcessingTarget;
    return SizedBox(
      height: ConsolePageRow.height,
      child: ConsoleSections(children: [
        SizedBox(
          // Without the lines of the surface.
          height: ConsolePageRow.height,
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(
                child: ConsoleSelect<String?>(
                  section: true,
                  expand: true,
                  maxWidth: double.infinity,
                  label: 'Output',
                  displayLabel: targets[target] ?? 'Choose',
                  value: target,
                  options: [
                    for (final entry in targets.entries)
                      (entry.key, entry.value),
                  ],
                  onChanged: _modePending
                      ? null
                      : (value) {
                          if (!mounted ||
                              value == null ||
                              _modePending ||
                              value == store.outputProcessingTarget) {
                            return;
                          }
                          widget.controlFocus?.value = null;
                          store.openOutputProcessing(value);
                        },
                ),
              ),
              if (target != null && store.outputIsMetered(target))
                Expanded(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd),
                    child:
                        OutputLevelMeter(meter: store.outputMeterFor(target)),
                  ),
                ),
            ],
          ),
        ),
      ]),
    );
  }

  /// The parts of an equalizer, each with a frequency of its own. The others
  /// belong to all of it.
  static Map<String, List<DestinationControlVm>> _bandsOf(
      List<DestinationControlVm> controls) {
    final bands = <String, List<DestinationControlVm>>{};
    for (final control in controls) {
      final id = control.id;
      if (id.endsWith('_freq')) {
        bands[id.substring(0, id.length - 5)] = [];
      }
    }
    for (final control in controls) {
      final end = control.id.lastIndexOf('_');
      if (end > 0) bands[control.id.substring(0, end)]?.add(control);
    }
    return bands;
  }

  /// What the names of these controls begin with.
  static String _shared(List<DestinationControlVm> controls) {
    final names = [for (final c in controls) c.label.split(' ')];
    var count = 0;
    while (names.every((n) =>
        n.length > count + 1 && n[count] == names.first[count])) {
      count++;
    }
    return names.first.take(count).join(' ');
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: widget.store,
        builder: (context, _) {
          final store = widget.store;
          final controls = store.outputProcessingControls;
          final target = store.outputProcessingTarget;
          final selected =
              controls.where((control) => control.target == target).toList();
          final surfaces =
              selected.map((control) => control.surface).toSet().toList();
          final strip = widget.stripStore;
          final selector = strip != null && strip.stripKey == target
              ? store.outputEqSelector
              : null;
          final stripCompressor = selector != null &&
              strip!.paramApplies('comp_on') &&
              !surfaces.contains('output_comp');
          if (stripCompressor) surfaces.add('output_comp');
          final routes = strip != null &&
              strip.stripKey == target &&
              widget.withRoutes?.call() == true &&
              StripProcessorPanel.hasRoutes(strip);
          if (routes && !surfaces.contains('output_controls')) {
            surfaces.add('output_controls');
          }
          final labels = {
            'output_peq': 'Parametric',
            'output_geq': selector == null ? 'Graphic EQ' : 'EQ',
            'output_comp': 'Comp',
            'output_delay': 'Delay',
            'output_feedback': 'Feedback',
            'output_controls': 'Output',
          };
          final order = labels.keys.toList();
          surfaces.sort((a, b) => order.indexOf(a).compareTo(order.indexOf(b)));
          final surface =
              surfaces.contains(_surface) ? _surface : surfaces.firstOrNull;
          final eq = surface == 'output_geq' ? selector : null;
          final tab = eq?.active == OutputEqKind.parametric
              ? ChannelTab.eq
              : surface == 'output_comp' && stripCompressor
                  ? ChannelTab.comp
                  : null;
          final processor = selected
              .where((control) =>
                  control.surface == surface &&
                  control != eq?.control &&
                  control.activeIn(selected) != false)
              .toList();
          final bands = eq?.active == OutputEqKind.graphic
              ? outputGeqBands(processor)
              : const <DestinationControlVm>[];
          final graphic = bands.isNotEmpty &&
              bands.length == processor.length &&
              bands.every((band) =>
                  band.numeric &&
                  band.unit == 'dB' &&
                  band.revision != null &&
                  band.generation != null &&
                  band.preset);
          Widget tile(DestinationControlVm control) =>
              _ControlTile(
                key: ValueKey((control.target, control.id)),
                store: store,
                control: control,
              );
          final title = eq?.active == OutputEqKind.graphic
              ? 'Graphic EQ'
              : surface == 'output_comp'
              // Whole on the key beside the controls.
              ? AppDesign.landscapePhone(MediaQuery.sizeOf(context))
                  ? 'Comp'
                  : 'Compressor'
              : labels[surface] ?? 'Output';
          final power = eq?.active == OutputEqKind.graphic &&
                  strip != null &&
                  strip.supports('eq_on')
              ? strip.paramBool('eq_on')
              : null;
          final own = surface != null && surface != 'output_controls';
          return InlineFeedbackScope(
            key: ValueKey((target, surface)),
            expand: true,
            builder: (context) {
              final actions = [
                if (own && surface != 'output_feedback')
                  ...outputProcessorActions(context, store, surface),
                if (surface == 'output_geq' &&
                    outputGeqBands(processor).isNotEmpty)
                  ConsoleMoreAction(
                    'Draw',
                    Icons.gesture,
                    (_) => showOutputGeqEditor(context, store),
                  ),
                ..._modeActions(context, eq),
              ];
              Widget body() {
                if (eq != null && eq.active == null) {
                  return const Center(child: Text('Waiting for EQ mode'));
                }
                if (tab != null) {
                  return StripProcessorPanel(
                    key: ValueKey((
                      strip!.connectionEpoch,
                      target,
                      tab,
                      eq?.control.revision
                    )),
                    store: strip,
                    selectedTab: tab,
                    eqMore: _modeActions(context, eq),
                    onFocus: (focus) => widget.controlFocus?.value = focus,
                  );
                }
                Widget controls() => ConsoleSections(children: [
                      ConsoleSectionBody(children: [
                        for (final control in processor) tile(control),
                      ]),
                    ]);
                if (routes && surface == 'output_controls') {
                  return StripProcessorPanel(
                    key: ValueKey((strip.connectionEpoch, target, 'routes')),
                    store: strip,
                    selectedTab: ChannelTab.input,
                    after: processor.isEmpty ? null : controls(),
                    afterHeight: AppDesign.panelPadding.vertical +
                        (AppDesign.touchTarget + AppDesign.spaceSm) *
                            processor.length,
                    onFocus: (focus) => widget.controlFocus?.value = focus,
                  );
                }
                if (processor.isEmpty) {
                  return Center(
                    child: Text(
                      strip?.capabilitiesReady == false
                          ? 'Reading the mixer'
                          : 'EQ and dynamics are not available now.',
                    ),
                  );
                }
                return _scrolled(
                  graphic
                      ? ConsoleProcessorFrame(
                          title: title,
                          head: ConsoleProcessorName(
                            title,
                            on: power ?? true,
                            locked: power != null,
                            onToggle: power == null || _modePending
                                ? null
                                : () => strip!.setEqOn(!power),
                          ),
                          on: power ?? true,
                          more: actions,
                          graph: OutputGeqBank(
                            key: ValueKey((
                              target,
                              eq!.control.epoch,
                              eq.control.generation,
                              eq.control.revision,
                            )),
                            store: store,
                            bands: bands,
                          ),
                        )
                      : own
                      ? _processor(surface, title, processor, actions)
                      : controls(),
                );
              }

              return Scaffold(
                backgroundColor: ConsolePalette.of(context).page,
                body: SafeArea(
                  top: false,
                  child: LayoutBuilder(builder: (context, box) {
                    final size = MediaQuery.sizeOf(context);
                    final side = size.width >= AppDesign.phoneBreakpoint ||
                        AppDesign.landscapePhone(size);
                    final parts = [
                      if (surfaces.length > 1)
                        for (final item in surfaces)
                          (
                            label: labels[item] ?? item,
                            icon: _icons[item] ?? Icons.tune,
                            open: item == surface,
                            onOpen: () {
                              if (item != surface) _selectSurface(item);
                            },
                          ),
                    ];
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Padding(
                          padding: const EdgeInsets.all(AppDesign.spaceMd),
                          child: _head(),
                        ),
                        Expanded(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              if (side && parts.isNotEmpty)
                                Container(
                                  width: (box.maxWidth * 178 / 1823)
                                          .clamp(128.0, 178.0) +
                                      AppDesign.spaceMd,
                                  padding: const EdgeInsets.only(
                                    left: AppDesign.spaceMd,
                                    bottom: AppDesign.spaceMd,
                                  ),
                                  child: _SideParts(parts),
                                ),
                              Expanded(
                                child: IgnorePointer(
                                  ignoring: _modePending,
                                  // The mixer changes its equalizer.
                                  child: Opacity(
                                    opacity: _modePending
                                        ? ConsolePalette.of(context)
                                            .dimmed(.55)
                                        : 1,
                                    child: body(),
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                        if (!side && parts.isNotEmpty) _BottomParts(parts),
                      ],
                    );
                  }),
                ),
              );
            },
          );
        },
      );

  static const _icons = {
    'output_peq': Icons.show_chart,
    'output_geq': Icons.equalizer,
    'output_comp': Icons.compress,
    'output_delay': Icons.timer_outlined,
    'output_feedback': Icons.hearing,
    'output_controls': Icons.output,
  };

  /// The page of a processor. The frame in it fills the height.
  Widget _scrolled(Widget child) => LayoutBuilder(
        builder: (context, box) => SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceMd,
            0,
            AppDesign.spaceMd,
            AppDesign.spaceMd,
          ),
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minHeight: math.max(0, box.maxHeight - AppDesign.spaceMd),
            ),
            child: child,
          ),
        ),
      );

  /// A processor from what the provider describes: its switch over the graph,
  /// then one band at a time, then the rest.
  Widget _processor(
    String surface,
    String title,
    List<DestinationControlVm> controls,
    List<ConsoleMoreAction> more,
  ) {
    final store = widget.store;
    final target = store.outputProcessingTarget;
    final grouped = surface == 'output_peq'
        ? _bandsOf(controls)
        : const <String, List<DestinationControlVm>>{};
    final bands = {
      for (final MapEntry(:key, value: rows) in grouped.entries)
        if (grouped.length > 1 && rows.length > 1) key: rows,
    };
    final gains = [
      for (final control in controls)
        if (surface == 'output_geq' &&
            RegExp(r'^geq\d+_gain$').hasMatch(control.id))
          control
    ];
    final rest = [
      for (final control in controls)
        if (!gains.contains(control) &&
            !bands.values.any((rows) => rows.contains(control)))
          control
    ];
    // One switch for all of it stands before its name.
    final switches = [
      for (final control in rest)
        if (control.isOffOn && control.id.endsWith('_on')) control
    ];
    final power = switches.length == 1 ? switches.single : null;
    rest.remove(power);
    final presses = [
      for (final control in rest)
        if (control.isPress) control
    ];
    rest.removeWhere(presses.contains);
    final listen = surface == 'output_comp' && target != null
        ? store.keyListenFor(target, gate: false)
        : null;
    // Beside the graph the first row has no room for both.
    final reductionBelow =
        listen != null && AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    final band = bands.containsKey(_band) ? _band : bands.keys.firstOrNull;
    Widget tile(DestinationControlVm control,
            {bool vertical = false, String? name, bool head = false}) =>
        _ControlTile(
          key: ValueKey((control.target, control.id)),
          store: store,
          control: control,
          vertical: vertical,
          name: name,
          head: head,
        );
    return ConsoleProcessorFrame(
      title: title,
      on: power == null || power.value != 0,
      head: power == null ? null : tile(power, name: title, head: true),
      end: surface == 'output_comp' && target != null
          ? Row(mainAxisSize: MainAxisSize.min, children: [
              if (!reductionBelow) ...[
                OutputReduction(meter: store.outputMeterFor(target)),
                const SizedBox(width: AppDesign.spaceSm),
              ],
              if (listen != null)
                KeyListenButton(store: store, control: listen),
            ])
          : null,
      more: more,
      graph: OutputProcessingGraph.draws(controls, surface)
          ? OutputProcessingGraph(
              controls: controls,
              surface: surface,
              response: surface == 'output_peq' && target != null
                  ? store.outputEqResponse(target)
                  : null,
            )
          : null,
      panels: [
        if (reductionBelow && target != null)
          ConsoleSections(children: [
            Container(
              height: ConsoleSectionRow.heightOf(context),
              padding:
                  const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
              child: Row(children: [
                const Expanded(
                  child: ExcludeSemantics(
                    child: ConsoleText('Reduction',
                        role: ConsoleTextRole.body,
                        tone: ConsoleTextTone.muted,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis),
                  ),
                ),
                OutputReduction(meter: store.outputMeterFor(target)),
              ]),
            ),
          ]),
        if (bands.isNotEmpty) ...[
          ConsoleKeys(
            fill: true,
            most: 8,
            leastWidth: AppDesign.touchTarget * 2,
            children: [
              for (final MapEntry(:key, value: rows) in bands.entries)
                ConsoleKey(
                  expand: true,
                  toggle: true,
                  outlined: true,
                  on: key == band,
                  horizontalPadding: AppDesign.spaceSm,
                  label: _shared(rows).isEmpty ? key : _shared(rows),
                  onPressed: () => setState(() => _band = key),
                ),
            ],
          ),
          ConsoleSections(children: [
            ConsoleSectionBody(children: [
              for (final control in bands[band]!)
                tile(control, name: _within(control, _shared(bands[band]!))),
            ]),
          ]),
        ],
        if (gains.isNotEmpty)
          ConsoleSections(children: [
            SizedBox(
              height: 310,
              child: ListView(
                scrollDirection: Axis.horizontal,
                children: [
                  for (final control in gains)
                    SizedBox(
                      width: 74,
                      child: tile(control, vertical: true),
                    ),
                ],
              ),
            ),
          ]),
        if (rest.isNotEmpty)
          ConsoleSections(children: [
            ConsoleSectionBody(
              children: [for (final control in rest) tile(control)],
            ),
          ]),
        if (presses.isNotEmpty)
          ConsoleKeys(
            fill: true,
            most: 3,
            leastWidth: AppDesign.touchTarget * 2,
            children: [for (final control in presses) tile(control)],
          ),
      ],
    );
  }

  /// The name of a control under the name of its band.
  static String _within(DestinationControlVm control, String band) {
    final name = control.label.substring(band.length).trimLeft();
    return name.isEmpty
        ? control.label
        : name[0].toUpperCase() + name.substring(1);
  }
}

typedef _Part = ({
  String label,
  IconData icon,
  bool open,
  VoidCallback onOpen,
});

/// The processors of an output at the left, where a channel has its own.
class _SideParts extends StatelessWidget {
  final List<_Part> parts;
  const _SideParts(this.parts);

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
        child: ConsoleSections(children: [
          for (final part in parts)
            SizedBox(
              height: ConsoleLinkRow.heightOf(context),
              child: _PartKey(part, side: true),
            ),
        ]),
      );
}

/// The processors of an output at the foot of a phone.
class _BottomParts extends StatelessWidget {
  final List<_Part> parts;
  const _BottomParts(this.parts);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Container(
      height: AppDesign.touchTarget +
          MediaQuery.textScalerOf(context).scale(AppDesign.body) * 1.3 +
          AppDesign.spaceSm,
      decoration: BoxDecoration(
        color: p.panel,
        border: Border(top: BorderSide(color: p.line)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (index, part) in parts.indexed) ...[
            if (index > 0) Container(width: 1, color: p.line),
            Expanded(child: _PartKey(part, side: false)),
          ],
        ],
      ),
    );
  }
}

class _PartKey extends StatelessWidget {
  final _Part part;
  final bool side;
  const _PartKey(this.part, {required this.side});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final color = part.open ? p.accent : p.mutedText;
    final icon = Icon(part.icon, size: AppDesign.iconSize, color: color);
    final name = ConsoleShrink(
      child: Text(
        part.label,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: AppDesign.type(
          side ? AppDesign.controlLabel : AppDesign.body,
          weight: FontWeight.w600,
          color: color,
        ),
      ),
    );
    return Semantics(
      button: true,
      excludeSemantics: true,
      selected: part.open,
      label: part.label,
      onTap: part.onOpen,
      child: ConsoleFocus(
        onTap: part.onOpen,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: part.onOpen,
          child: Container(
            color: !part.open
                ? null
                : side
                ? p.selectionFill
                : p.navigationSelected,
            foregroundDecoration: side
                ? null
                : BoxDecoration(
                    border: Border(
                      top: BorderSide(
                        color: part.open
                            ? p.navigationMark
                            : p.navigationMark.withValues(alpha: 0),
                        width: AppDesign.spaceXs,
                      ),
                    ),
                  ),
            padding: EdgeInsets.symmetric(
              horizontal: side ? AppDesign.spaceMd : AppDesign.spaceSm,
            ),
            child: side
                ? Row(
                    spacing: AppDesign.spaceSm,
                    children: [icon, Expanded(child: name)],
                  )
                : Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    spacing: AppDesign.spaceXs,
                    children: [icon, name],
                  ),
          ),
        ),
      ),
    );
  }
}

/// A drag commits once on release. The captured descriptor is retained so a
/// peer edit or connection change during the gesture rejects the stale write.

class _ControlTile extends StatefulWidget {
  final OutputProcessingStore store;
  final DestinationControlVm control;
  final bool vertical;

  /// Shown instead of its own name, which is still spoken.
  final String? name;

  /// The switch of a processor, before the name of it.
  final bool head;
  const _ControlTile({
    super.key,
    required this.store,
    required this.control,
    this.vertical = false,
    this.name,
    this.head = false,
  });
  @override
  State<_ControlTile> createState() => _ControlTileState();
}

class _ControlTileState extends State<_ControlTile> {
  DestinationControlVm? _dragControl;
  int? _dragAccessEpoch;
  double? _draft;
  bool _pending = false;
  Future<String?>? _answer;

  @override
  void didUpdateWidget(covariant _ControlTile oldWidget) {
    super.didUpdateWidget(oldWidget);
    final captured = _dragControl;
    if (captured != null &&
        !widget.store.destinationControlIsCurrent(captured)) {
      _draft = null;
      // Keep the captured descriptor until release: never substitute a new
      // session/value for a gesture that started against an older one.
    }
  }

  Future<void> _commit(DestinationControlVm control, double value) async {
    if (_dragControl != null &&
        _dragAccessEpoch != widget.store.controlAccessEpoch) {
      setState(() {
        _draft = null;
        _dragControl = null;
      });
      return;
    }
    // The cap stays where it was left until the mixer answers.
    setState(() {
      _pending = true;
      _draft = control.numeric ? value : null;
      _dragControl = null;
    });
    final answer = widget.store.setDestinationControl(control, value);
    unawaited(Future<void>.delayed(
      const Duration(milliseconds: confirmTimeoutMs),
      () {
        // No answer in time, so the known value shows again.
        if (mounted && _pending && identical(answer, _answer)) {
          setState(() => _draft = null);
        }
      },
    ));
    _answer = answer;
    final error = await answer;
    if (!mounted) return;
    setState(() {
      _pending = false;
      _draft = null;
    });
    if (error != null) {
      InlineFeedbackScope.show(context, error);
    }
  }

  /// Types a number, or shows the choices.
  void _edit({bool choice = false}) {
    final store = widget.store;
    showConsoleDialog<void>(
      context,
      builder: (_) => DestinationControlEditor(
        quickChoice: choice,
        changes: store,
        control: widget.control,
        accessEpoch: () => store.controlAccessEpoch,
        isCurrent: (row) =>
            mounted &&
            widget.store == store &&
            widget.control == row &&
            store.outputProcessingTarget == row.target &&
            store.destinationControlIsCurrent(row),
        apply: store.setDestinationControl,
      ),
    );
  }

  String _text(DestinationControlVm control, double value) {
    if (control.id == 'comp_ratio' && value == 101) return '∞:1';
    for (final position in control.positions) {
      if (position.value == value) return position.label;
    }
    return '${value.toStringAsFixed(control.decimals)} ${control.unit}'.trim();
  }

  @override
  Widget build(BuildContext context) {
    final control = widget.control;
    final palette = ConsolePalette.of(context);
    final enabled =
        !_pending &&
        control.activeIn(widget.store.outputProcessingControls) == true &&
        widget.store.destinationControlIsCurrent(control);
    final name =
        '${widget.name ?? control.label}'
        '${!_pending && control.authority == 'accepted' ? ' (unconfirmed)' : ''}';
    final spoken = '${control.destinationName}, ${control.label}';
    if (widget.head) {
      final on = control.available && control.value == 1;
      return ConsoleProcessorName(
        name,
        semanticLabel: spoken,
        on: on,
        locked: true,
        onToggle: enabled ? () => _commit(control, on ? 0 : 1) : null,
      );
    }
    if (control.isPress) {
      return ConsoleKey(
        expand: true,
        outlined: true,
        horizontalPadding: AppDesign.spaceSm,
        label: name,
        semanticLabel: spoken,
        onPressed: enabled ? () => _commit(control, 1) : null,
      );
    }
    if (!control.numeric) {
      if (control.insertSource || control.choices.length > 3) {
        return ConsoleChoiceRow(
          label: name,
          semanticLabel: spoken,
          value: control.valueLabel ?? '–',
          onTap: enabled && control.value != null
              ? () => _edit(choice: true)
              : null,
        );
      }
      if (control.isOffOn) {
        return ConsoleSwitchRow(
          label: name,
          semanticLabel: spoken,
          value: control.available && control.value == 1,
          onChanged: enabled ? (on) => _commit(control, on ? 1 : 0) : null,
        );
      }
      return ConsoleChoicesRow<double>(
        label: name,
        semanticLabel: spoken,
        options: [
          for (final choice in control.choices) (choice.value, choice.label),
        ],
        selected: control.available ? control.value : null,
        onSelected: enabled ? (value) => _commit(control, value) : null,
      );
    }
    final value = _draft ?? control.value;
    if (value == null) return ConsoleReadoutRow(label: name, value: '–');
    final logarithmic = control.unit == 'Hz' && (control.min ?? 0) > 0;
    double position(double v) => logarithmic
        ? math.log(v / control.min!) / math.log(control.max! / control.min!)
        : v;
    double engineering(double v) => logarithmic
        ? control.min! * math.pow(control.max! / control.min!, v)
        : v;
    final reset = numericResetValue(control.min!, control.max!,
        nativeDefault: control.descriptor['default']);
    void begin() {
      if (_dragControl != null) return;
      _dragControl = control;
      _dragAccessEpoch = widget.store.controlAccessEpoch;
    }

    void finish(double v) {
      final captured = _dragControl;
      if (captured != null) _commit(captured, engineering(v));
    }

    if (widget.vertical) {
      return DecoratedBox(
        decoration: BoxDecoration(
          border: Border(right: BorderSide(color: palette.line)),
        ),
        child: Column(
          children: [
            ConsoleButton(
              variant: ConsoleButtonVariant.quiet,
              onPressed: enabled ? _edit : null,
              label: _text(control, value),
            ),
            Expanded(
              child: Semantics(
                label: spoken,
                customSemanticsActions: enabled && reset != null
                    ? {
                        const CustomSemanticsAction(label: 'Reset'): () =>
                            _commit(control, reset),
                      }
                    : null,
                child: GestureDetector(
                  excludeFromSemantics: true,
                  onDoubleTap: enabled && reset != null
                      ? () => _commit(control, reset)
                      : null,
                  child: RotatedBox(
                    quarterTurns: 3,
                    child: Slider(
                      allowedInteraction: SliderInteraction.slideOnly,
                      min: logarithmic ? 0 : control.min!,
                      max: logarithmic ? 1 : control.max!,
                      value: position(value.clamp(control.min!, control.max!)),
                      semanticFormatterCallback: (v) =>
                          _text(control, engineering(v)),
                      onChangeStart: enabled ? (_) => begin() : null,
                      onChanged: enabled
                          ? (v) => setState(() => _draft = engineering(v))
                          : null,
                      onChangeEnd: enabled ? finish : null,
                    ),
                  ),
                ),
              ),
            ),
            ConsoleText(
              name,
              role: ConsoleTextRole.smallLabel,
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      );
    }
    return ValueEntry(
      type: _edit,
      child: ConsoleSlider(
        headed: true,
        label: name,
        semanticLabel: spoken,
        text: _text(control, value),
        format: (v) => _text(control, engineering(v)),
        value: position(value.clamp(control.min!, control.max!)),
        min: logarithmic ? 0 : control.min!,
        max: logarithmic ? 1 : control.max!,
        resetEnabled: reset != null,
        resetValue: reset == null ? null : position(reset),
        sent: _pending,
        enabled: enabled || _pending,
        onFocus: () {},
        onChanged: (v) {
          begin();
          setState(() => _draft = engineering(v));
        },
        onChangeEnd: finish,
        // Nothing was sent yet.
        onChangeCancel: () {
          if (_dragControl == null) return;
          setState(() {
            _draft = null;
            _dragControl = null;
          });
        },
      ),
    );
  }
}
