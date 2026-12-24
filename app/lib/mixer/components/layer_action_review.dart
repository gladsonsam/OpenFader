import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../core/in_sight.dart';
import '../../core/layer_action.dart';
import '../../core/plain_key.dart';
import '../../core/strip_name.dart';
import '../../ui/console.dart';
import '../design.dart';

part 'scene_remap_review.dart';

Future<void> showLayerActionReview(
  BuildContext context,
  LayerActionHandle handle,
  String main,
  String focus,
  bool Function() visible,
  String Function(String key) placeOf,
) => showConsoleDialog<void>(context,
  barrierDismissible: false,
  builder: (_) => _StripPlaces(
    placeOf: placeOf,
    child: _Review(initial: handle, main: main, focus: focus, visible: visible),
  ),
);

Future<void> showSelectiveRecall(
  BuildContext context, {
  required String scene,
  required Future<SceneRecallMenu> Function() load,
  required bool Function() visible,
  required String Function(String key) placeOf,
}) => showConsoleDialog<void>(context,
  barrierDismissible: false,
  builder: (_) => _StripPlaces(
    placeOf: placeOf,
    child: _Review(scene: scene, load: load, visible: visible),
  ),
);

/// Tells the rows which strip a key is.
class _StripPlaces extends InheritedWidget {
  final String Function(String key) placeOf;
  const _StripPlaces({required this.placeOf, required super.child});

  /// The place of a strip, and its name where somebody gave it one.
  static (String place, String? name) of(
    BuildContext context,
    String key,
    String name,
  ) {
    final places = context.getInheritedWidgetOfExactType<_StripPlaces>();
    final place = places?.placeOf(key) ?? plainKey(key);
    final own = name.trim();
    return (
      place,
      own.isEmpty || sameStripName(own, place) || sameStripName(own, key)
          ? null
          : own,
    );
  }

  @override
  bool updateShouldNotify(_StripPlaces old) => placeOf != old.placeOf;
}

class _Review extends StatefulWidget {
  final LayerActionHandle? initial;
  final String? focus, main, scene;
  final Future<SceneRecallMenu> Function()? load;
  final bool Function() visible;
  const _Review({
    this.initial,
    this.focus,
    this.main,
    this.scene,
    this.load,
    required this.visible,
  });

  @override
  State<_Review> createState() => _ReviewState();
}

class _ReviewState extends State<_Review> with WidgetsBindingObserver {
  LayerReview review = const LayerReview(LayerStage.checking);
  LayerActionHandle? handle;
  SceneRecallMenu? menu;
  LayerField field = LayerField.mute;
  final selected = <String>{};
  SceneRemapMenu? remap;
  LayerField? originalField;
  final mapping = <String, String>{};
  bool readingRemap = false;
  bool closed = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (closed || !mounted) return;
      if (widget.load != null) {
        _load();
      } else {
        _prepare(widget.initial);
      }
    });
  }

  Future<void> _load() async {
    SceneRecallMenu result;
    try {
      result = await widget.load!();
    } catch (_) {
      result = const SceneRecallMenu.disabled('Could not read the scene.');
    }
    if (!mounted || closed) return;
    setState(() {
      if (result.inputs.isEmpty && result.loadRemap == null) {
        review = LayerReview(
          LayerStage.stopped,
          message: result.unavailable ?? 'No inputs can be changed here.',
        );
      } else {
        menu = result;
        if (result.inputs.isNotEmpty) {
          field = LayerField.values.firstWhere(result.inputs.containsKey);
        }
      }
    });
  }

  Future<void> _openRemap() async {
    final load = menu?.loadRemap;
    if (load == null || readingRemap || remap != null || closed) return;
    setState(() => readingRemap = true);
    SceneRemapMenu result;
    try {
      result = await load();
    } catch (_) {
      result = const SceneRemapMenu.disabled();
    }
    if (!mounted || closed || menu?.loadRemap != load) return;
    setState(() {
      readingRemap = false;
      originalField = field;
      remap = result;
      if (result.inputs.isNotEmpty && !result.inputs.containsKey(field)) {
        field = LayerField.values.firstWhere(result.inputs.containsKey);
      }
    });
  }

  void _backToInputs() {
    final original = originalField;
    if (original == null || remap == null || closed) return;
    setState(() {
      field = original;
      originalField = null;
      remap = null;
      mapping.clear();
    });
  }

  void _prepare(LayerActionHandle? next) {
    if (!mounted || closed || readingRemap || handle != null) return;
    setState(() {
      menu = null;
      remap = null;
      handle = next;
      if (next == null) {
        review = const LayerReview(LayerStage.stopped, message: 'Scene changed. Review again.');
      }
    });
    final route = ModalRoute.of(context);
    next?.reviewActions(
      () =>
          !closed &&
          mounted &&
          widget.visible() &&
          route?.isCurrent == true &&
          appInSight(WidgetsBinding.instance.lifecycleState),
      (next) {
        if (mounted && !closed) setState(() => review = next);
      },
    );
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!appInSight(state)) handle?.cancelActions();
  }

  void _close() {
    closed = true;
    handle?.cancelActions();
    Navigator.pop(context);
  }

  @override
  void dispose() {
    closed = true;
    WidgetsBinding.instance.removeObserver(this);
    handle?.cancelActions();
    super.dispose();
  }

  /// Only what the scene has inputs for.
  Widget _fields(Map<LayerField, List<SavedInput>> inputs) {
    final options = LayerField.values.where(inputs.containsKey).toList();
    return Padding(
      padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
      child: ConsoleKeys(
        fill: true,
        columns: options.length,
        children: [
          for (final option in options)
            ConsoleKey(
              label: option.title,
              on: option == field,
              toggle: true,
              outlined: true,
              expand: true,
              horizontalPadding: AppDesign.spaceSm,
              onPressed: () {
                if (field == option) return;
                setState(() {
                  field = option;
                  if (remap == null) {
                    selected.clear();
                  } else {
                    mapping.clear();
                  }
                });
              },
            ),
        ],
      ),
    );
  }

  Widget _picker(SceneRecallMenu options, ConsolePalette p) {
    final inputs = options.inputs[field]!;
    final groups = <List<SavedInput>>[];
    for (var i = 0; i < inputs.length;) {
      final row = inputs[i++];
      groups.add([row, if (row.partner != null) inputs[i++]]);
    }

    Widget detail(SavedInput row) {
      final (place, name) = _StripPlaces.of(
        context,
        row.action.strip,
        row.name,
      );
      return Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name ?? place, style: mixerType(context, 15)),
                Text(
                  name == null ? row.source : '$place · ${row.source}',
                  style: mixerType(context, 13, color: p.mutedText),
                ),
              ],
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Text(
            row.action.target.label,
            style: mixerType(
              context,
              14,
              color: row.action.target.value == false ? p.amber : p.text,
            ),
          ),
        ],
      );
    }

    return ListView.builder(
      key: ValueKey(field),
      shrinkWrap: true,
      itemCount: groups.length,
      itemBuilder: (context, index) {
        final group = groups[index];
        final keys = group.map((row) => row.action.strip);
        final checked = selected.containsAll(keys);
        return CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          value: checked,
          title: Column(
            children: [
              detail(group.first),
              if (group.length > 1) ...[const SizedBox(height: AppDesign.spaceSm), detail(group.last)],
            ],
          ),
          onChanged: !checked && selected.length + group.length > options.limit
              ? null
              : (value) => setState(() {
                  if (value == true) {
                    selected.addAll(keys);
                  } else {
                    selected.removeAll(keys);
                  }
                }),
        );
      },
    );
  }

  Widget _row(int index, LayerActionRow row, ConsolePalette p) {
    final target = row.action.target;
    final same = row.before == target;
    final louder = switch (row.action.field) {
      LayerField.mute => target.value == false,
      LayerField.fader => (target.value as num) > (row.before.value as num),
      LayerField.pan => false,
    };
    final running = review.stage == LayerStage.running;
    final stopped = review.stage == LayerStage.stopped;
    final active =
        running && index >= review.completed && index < review.completed + review.stepWidth;
    final status = switch (row.outcome) {
      LayerOutcome.uncertain => 'Check mixer',
      LayerOutcome.unchanged => 'Unchanged',
      LayerOutcome.verified => 'Confirmed',
      LayerOutcome.untouched =>
        stopped
            ? 'Not run'
            : active
            ? 'Checking…'
            : same
            ? 'No change'
            : row.action.field != LayerField.mute
            ? 'From ${row.before.label}'
            : row.companion != null
            ? row.companion!.label
            : row.before.value == true
            ? 'Now muted'
            : 'Now unmuted',
    };
    final isUnknown = row.outcome == LayerOutcome.uncertain;
    final done = index < review.completed;
    final checked = review.stage == LayerStage.verified && row.outcome == LayerOutcome.verified;
    final color = isUnknown
        ? p.amber
        : done
        ? p.accent
        : active
        ? p.bus
        : p.mutedText;
    final marker = SizedBox(
      width: 28,
      child: done || isUnknown
          ? Icon(
              isUnknown ? Icons.warning_amber_rounded : Icons.check,
              semanticLabel: checked ? status : null,
              color: color,
              size: AppDesign.removeIconSize,
            )
          : Text('${index + 1}', style: mixerType(context, 14, color: color)),
    );
    if (row.origin case final origin?) {
      return _RemapReceipt(
        origin: origin,
        row: row,
        marker: marker,
        status: done || stopped || active || same ? status : null,
        color: color,
        highlight: !same && louder && !done,
      );
    }
    final (place, name) = _StripPlaces.of(context, row.action.strip, row.name);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
      child: Row(
        children: [
          marker,
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    if (row.shared) ...[
                      Icon(Icons.link, size: AppDesign.removeIconSize, color: p.bus, semanticLabel: 'Shared control'),
                      const SizedBox(width: AppDesign.spaceXs),
                    ],
                    if (row.action.field == LayerField.fader && row.companion != null) ...[
                      Icon(
                        row.companion!.value == true ? Icons.volume_off_outlined : Icons.tune,
                        semanticLabel: row.companion!.value == true
                            ? '${widget.main} strip fader, muted'
                            : '${widget.main} strip fader, unmuted',
                        size: AppDesign.removeIconSize,
                        color: p.bus,
                      ),
                      const SizedBox(width: AppDesign.spaceXs),
                    ],
                    Expanded(child: Text(name ?? place, style: mixerType(context, 15))),
                  ],
                ),
                Text(
                  name == null ? row.source : '$place · ${row.source}',
                  style: mixerType(context, 13, color: p.mutedText),
                ),
              ],
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              Text(
                target.label,
                style: mixerType(context, 14, color: !same && louder && !done ? p.amber : p.text),
              ),
              if (!checked) Text(status, style: mixerType(context, 12, color: color)),
            ],
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final shown = review;
    final options = menu;
    final mapped = remap;
    final chosenField = field;
    final choices = mapped?.inputs ?? options?.inputs;
    final choosing = choices != null && choices.containsKey(field) && !readingRemap;
    final selectedCount = mapped != null ? mapping.length : selected.length;
    final limit = mapped?.limit ?? options?.limit ?? 0;
    final action = mapped == null ? 'Inputs' : 'Remap';
    final excluded = mapped?.excluded ?? const <String, String>{};
    final notice = mapped == null ? options?.unavailable : mapped.unavailable;
    final rows = shown.rows;
    final ready = shown.stage == LayerStage.ready;
    final running = shown.stage == LayerStage.running;
    final stopped = shown.stage == LayerStage.stopped;
    final changes = rows.where((row) => row.before != row.action.target);
    final unmute = changes.where((row) => row.action.target.value == false).length;
    final mute = changes.where((row) => row.action.target.value == true).length;
    final levels = changes.where((row) => row.action.field == LayerField.fader).length;
    final mixed = widget.scene == null && rows.any((row) => row.action.field == LayerField.fader);
    final singleLevel = mixed && rows.length == 1 && levels == 1;
    final summary = [
      if (changes.isEmpty)
        'No changes'
      else if (mixed) ...[
        if (mute > 0) 'Mute $mute',
        if (levels > 0) '$levels ${widget.main} ${levels == 1 ? 'fader' : 'faders'}',
        if (unmute > 0) 'Unmute $unmute',
      ] else if (field == LayerField.mute) ...[
        if (mute > 0) 'Mute $mute',
        if (unmute > 0) 'Unmute $unmute',
        'All mixes',
      ] else ...[
        changes.length == 1 ? '1 change' : '${changes.length} changes',
        'No fade',
      ],
    ].join(' · ');
    final label = widget.scene == null ? 'actions' : field.title.toLowerCase();
    final count = '${shown.completed}/${rows.length}';
    final title = switch (shown.stage) {
      LayerStage.checking when readingRemap => 'Reading inputs…',
      LayerStage.checking when choosing =>
        '$action · $selectedCount/${math.min(limit, choices[field]!.length)}',
      LayerStage.checking when options != null => action,
      LayerStage.checking =>
        widget.scene != null && handle == null ? 'Reading scene…' : 'Reading $label…',
      LayerStage.ready => singleLevel ? '${widget.main} fader' : 'Review $label',
      LayerStage.running => 'Checking · $count',
      LayerStage.verified => 'Confirmed · $count',
      LayerStage.stopped => rows.isEmpty ? 'Unavailable' : 'Stopped · $count',
    };
    return PopScope(
      canPop: !running,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && running) handle?.cancelActions();
      },
      child: Dialog(
        backgroundColor: p.panel,
        insetPadding: AppDesign.panelPadding,
        shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
        child: Semantics(
          namesRoute: true,
          explicitChildNodes: true,
          label: 'Review $label',
          child: LayoutBuilder(
          builder: (context, constraints) => SingleChildScrollView(
            child: Container(
              width: 424,
              constraints: BoxConstraints(maxHeight: math.max(340, constraints.maxHeight)),
              padding: AppDesign.panelPadding,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Semantics(
                              liveRegion: true,
                              child: Text(
                                title,
                                style: mixerType(context, 18, weight: FontWeight.w600),
                              ),
                            ),
                            if (widget.scene case final scene?)
                              Text(
                                scene,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: mixerType(context, 13, color: p.mutedText),
                              ),
                          ],
                        ),
                      ),
                      if (options?.loadRemap != null && !readingRemap)
                        ConsoleIconButton(label: mapped == null ? 'Remap inputs' : 'Back to inputs', onPressed: mapped == null ? _openRemap : _backToInputs, child: Icon(mapped == null ? Icons.alt_route : Icons.arrow_back, size: AppDesign.iconSize)),
                    ],
                  ),
                  if (!readingRemap && notice != null)
                    Text(notice, style: mixerType(context, 14, color: p.mutedText)),
                  if (ready && !singleLevel)
                    Text(summary, style: mixerType(context, 15, color: p.amber)),
                  if (ready && widget.focus != null && (!mixed || widget.focus != widget.main))
                    Text(
                      'Then ${widget.focus}',
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: mixerType(context, 13, color: p.mutedText),
                    ),
                  ConsoleStatusLine(shown.message),
                  if (stopped && shown.completed > 0)
                    Text('Completed steps stay in place.', style: mixerType(context, 13)),
                  const SizedBox(height: AppDesign.spaceSm),
                  if (choosing) ...[
                    _fields(choices),
                    if (mapped == null) ...[
                      if (choices[field]!.any((row) => row.partner != null))
                        Text(
                          'Linked inputs selected together',
                          style: mixerType(context, 13, color: p.mutedText),
                        ),
                      Flexible(child: ConsoleMoreBelow(child: _picker(options!, p))),
                    ] else
                      Flexible(
                        child: ConsoleSections(children: [Flexible(child: ConsoleMoreBelow(surface: p.well, child: _RemapPicker(
                          menu: mapped,
                          field: field,
                          mapping: mapping,
                          onChanged: (from, to) {
                            if (!mounted ||
                                closed ||
                                !identical(mapped, remap) ||
                                field != chosenField) {
                              return;
                            }
                            setState(() {
                              if (to == null) {
                                mapping.remove(from);
                              } else if (mapped.canMap(field, from, to) &&
                                  !mapping.containsValue(to) &&
                                  (mapping.containsKey(from) || mapping.length < mapped.limit)) {
                                mapping[from] = to;
                              }
                            });
                          },
                        )))]),
                      ),
                  ],
                  if (excluded.isNotEmpty) _RemapExclusions(excluded),
                  ConsoleBusyBar(
                    busy:
                        readingRemap ||
                        running ||
                        shown.stage == LayerStage.checking && options == null,
                    value: running ? shown.completed / rows.length : null,
                    color: p.bus,
                  ),
                  if (rows.isNotEmpty)
                    Flexible(
                      child: ConsoleMoreBelow(child: ListView.separated(
                        shrinkWrap: true,
                        itemCount: rows.length,
                        itemBuilder: (context, i) => _row(i, rows[i], p),
                        separatorBuilder: (_, _) => Divider(color: p.line, height: 1),
                      )),
                    ),
                  const SizedBox(height: AppDesign.spaceSm),
                  Align(
                    alignment: Alignment.centerRight,
                    child: Wrap(
                      alignment: WrapAlignment.end,
                      spacing: AppDesign.spaceSm,
                      children: [
                        if (running)
                          ConsoleButton(label: 'Stop', variant: ConsoleButtonVariant.primary, size: ConsoleButtonSize.regular, onPressed: handle?.cancelActions, leading: const Icon(Icons.stop, size: AppDesign.iconSize))
                        else
                          ConsoleButton(label: ready || shown.stage == LayerStage.checking ? 'Cancel' : 'Done', size: ConsoleButtonSize.regular, onPressed: _close),
                        if (choosing)
                          ConsoleButton(label: 'Review', variant: ConsoleButtonVariant.primary, size: ConsoleButtonSize.regular, onPressed: selectedCount == 0
                                ? null
                                : () {
                                    if (field != chosenField ||
                                        !identical(menu, options) ||
                                        !identical(remap, mapped)) {
                                      return;
                                    }
                                    _prepare(
                                      mapped == null
                                          ? options!.choose?.call(field, selected)
                                          : mapped.choose(field, mapping),
                                    );
                                  })
                        else if (ready)
                          ConsoleButton(label: changes.isEmpty
                                  ? 'Verify'
                                  : widget.scene == null
                                  ? 'Run'
                                  : 'Recall $label', variant: ConsoleButtonVariant.primary, size: ConsoleButtonSize.regular, onPressed: () => handle?.runActions(shown)),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
        ),
      ),
    );
  }
}
