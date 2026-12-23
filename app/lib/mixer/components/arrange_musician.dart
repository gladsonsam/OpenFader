import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../design.dart';
import '../mixer_layers.dart';
import '../musician_layout.dart';
import 'layer_step_editor.dart';
import 'musician_grid.dart';

/// The preview receives snapshots only. None of its gestures can send audio
/// commands, including when editing the active layer.
Future<void> arrangeMusicianLayer(
  BuildContext context, {
  required MusicianCatalog catalog,
  required MixerLayer layer,
  required List<LayerChannelOption> channels,
  required Future<void> Function(MusicianLayout? layout) save,
}) => Navigator.of(context).push<void>(
  MaterialPageRoute<void>(
    fullscreenDialog: true,
    builder: (_) => _Editor(
      layer: layer,
      catalog: catalog,
      names: _channelNames(channels),
      save: save,
    ),
  ),
);

Map<String, String> _channelNames(List<LayerChannelOption> channels) {
  final seen = <String>{};
  final repeated = <String>{
    for (final row in channels)
      if (!seen.add(row.name.toLowerCase())) row.name.toLowerCase(),
  };
  return {
    for (final row in channels)
      row.key: row.source != null && repeated.contains(row.name.toLowerCase())
          ? '${row.name} · ${row.source}'
          : row.name,
  };
}

class _Editor extends StatefulWidget {
  final MixerLayer layer;
  final MusicianCatalog catalog;
  final Map<String, String> names;
  final Future<void> Function(MusicianLayout? layout) save;
  const _Editor({
    required this.layer,
    required this.catalog,
    required this.names,
    required this.save,
  });

  @override
  State<_Editor> createState() => _EditorState();
}

class _EditorState extends State<_Editor> {
  late MusicianLayout layout;
  final undo = <MusicianLayout>[];
  int? dragging;
  MusicianLayout? original;
  bool saving = false;
  String? error;

  @override
  void initState() {
    super.initState();
    final mix = widget.catalog.activeMix;
    final sources = widget.catalog.mixes[mix]?.sources;
    final keys = widget.layer.channelKeys.where((key) => sources?.contains(key) ?? false).toList();
    const height = 3;
    const most = MusicianLayout.columns * (MusicianLayout.maxRows ~/ height);
    if (widget.layer.arrangementFor(widget.catalog.endpoint) == null) {
      final left = widget.layer.channelKeys.where((key) => !isSpace(key)).length - keys.take(most).length;
      if (left > 0) {
        error = '$left ${left == 1 ? 'channel has' : 'channels have'} no level in this mix.';
      }
    }
    layout =
        widget.layer.arrangementFor(widget.catalog.endpoint) ??
        MusicianLayout([
          if (mix != null)
            for (final (i, key) in keys.take(most).indexed)
              MusicianTile(
                control: MusicianControl.level,
                mix: mix,
                strip: key,
                x: i % MusicianLayout.columns,
                y: i ~/ MusicianLayout.columns * height,
                width: 1,
                height: height,
              ),
        ]);
  }

  void _record(MusicianLayout before) {
    if (undo.length == 40) undo.removeAt(0);
    undo.add(before);
    error = null;
  }

  void _move(Offset delta, Size step) {
    final source = original;
    final index = dragging;
    if (source == null || index == null) return;
    final tile = source.tiles[index];
    final next = tile.place(
      x: (tile.x + (delta.dx / step.width).round()).clamp(0, MusicianLayout.columns - tile.width),
      y: (tile.y + (delta.dy / step.height).round()).clamp(0, MusicianLayout.maxRows - tile.height),
    );
    final current = layout.tiles[index];
    if (current.x == next.x && current.y == next.y) return;
    final tiles = [...source.tiles]..[index] = next;
    // Adjacent controls of identical size can swap without a spare cell.
    final other = source.tiles.indexWhere(
      (it) =>
          it.x == next.x && it.y == next.y && it.width == next.width && it.height == next.height,
    );
    if (other >= 0 && other != index) {
      tiles[other] = source.tiles[other].place(x: tile.x, y: tile.y);
    }
    final candidate = MusicianLayout(tiles);
    if (candidate.valid) setState(() => layout = candidate);
  }

  void _finishMove({bool cancel = false}) {
    final before = original;
    if (before == null) return;
    setState(() {
      if (cancel) {
        layout = before;
      } else if (layout != before) {
        _record(before);
      }
      dragging = null;
      original = null;
    });
  }

  Future<void> _choose(int x, int y, [int? index]) async {
    if (saving || dragging != null) return;
    final choice = await showModalBottomSheet<({MusicianTile? tile})>(
      context: context,
      backgroundColor: ConsolePalette.of(context).background,
      isScrollControlled: true,
      showDragHandle: true,
      useSafeArea: true,
      builder: (_) => _ChooseTile(
        x: x,
        y: y,
        layout: layout,
        index: index,
        catalog: widget.catalog,
        names: widget.names,
      ),
    );
    if (choice == null || !mounted) return;
    final tiles = [...layout.tiles];
    if (choice.tile == null) {
      if (index == null) return;
      tiles.removeAt(index);
    } else if (index != null) {
      tiles[index] = choice.tile!;
    } else {
      tiles.add(choice.tile!);
    }
    setState(() {
      _record(layout);
      layout = MusicianLayout(tiles);
    });
  }

  Future<void> _save() async {
    if (saving || dragging != null) return;
    setState(() => saving = true);
    try {
      await widget.save(layout.tiles.isEmpty ? null : layout);
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (!mounted) return;
      setState(() {
        saving = false;
        error = e is StateError ? e.message : 'Could not save the layout.';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final removing = layout.tiles.isEmpty;
    final canSave = removing
        ? widget.layer.arrangementFor(widget.catalog.endpoint) != null
        : layout.valid;
    return PopScope(
      canPop: !saving,
      child: Scaffold(
        backgroundColor: p.background,
        appBar: AppBar(
          backgroundColor: p.panel,
          foregroundColor: p.text,
          title: Text(widget.layer.name, maxLines: 1, overflow: TextOverflow.ellipsis),
          actions: [
            ConsoleIconButton(label: 'Undo', onPressed: undo.isEmpty || saving || dragging != null
                  ? null
                  : () => setState(() {
                      layout = undo.removeLast();
                      error = null;
                    }), child: const Icon(Icons.undo)),
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: ConsoleButton(label: removing ? 'Use strips' : 'Save', variant: ConsoleButtonVariant.primary, onPressed: saving || !canSave || dragging != null ? null : _save),
            ),
          ],
        ),
        body: SafeArea(
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 920),
              child: Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 12),
                    child: Text(
                      error ?? 'Tap a space to add · Hold to move',
                      style: mixerType(context, 14, color: error == null ? p.mutedText : p.amber),
                    ),
                  ),
                  Expanded(
                    child: AbsorbPointer(
                      absorbing: saving,
                      child: MusicianGrid(
                        layout: layout,
                        add: _choose,
                        builder: (index, step) {
                          final tile = layout.tiles[index];
                          final moving = dragging == index;
                          final mix = widget.catalog.mixes[tile.mix]?.name ?? tile.mix;
                          final name = widget.names[tile.strip] ?? tile.strip ?? mix;
                          final title = tile.actionTitle(name, (key) => widget.names[key] ?? key);
                          final valid = widget.catalog.supports(tile);
                          final accent = !valid
                              ? p.amber
                              : switch (tile.control) {
                                  MusicianControl.level => p.accent,
                                  MusicianControl.shortcut => p.bus,
                                  MusicianControl.mute => p.readable(p.mute),
                                };
                          return GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onTap: () => _choose(tile.x, tile.y, index),
                            onLongPressStart: (_) {
                              if (dragging != null) return;
                              setState(() {
                                dragging = index;
                                original = layout;
                              });
                            },
                            onLongPressMoveUpdate: (d) {
                              if (dragging == index) {
                                _move(d.offsetFromOrigin, step);
                              }
                            },
                            onLongPressEnd: (_) {
                              if (dragging == index) _finishMove();
                            },
                            onLongPressCancel: () {
                              if (dragging == index) _finishMove(cancel: true);
                            },
                            child: DecoratedBox(
                              decoration: BoxDecoration(
                                color: moving ? p.selectionFill : p.chip,
                                borderRadius: AppDesign.radius,
                                border: Border.all(
                                  color: moving ? p.accent : p.lineCtl,
                                  width: moving ? 2 : 1,
                                ),
                              ),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 8),
                                child: Column(
                                  mainAxisAlignment: MainAxisAlignment.center,
                                  children: [
                                    if (valid && tile.singleLevel)
                                      MusicianLabel(
                                        widget.catalog.mixes['main']?.name ?? 'Main',
                                        color: accent,
                                        secondary: true,
                                      )
                                    else if (!valid || tile.control != MusicianControl.level)
                                      Icon(
                                        !valid
                                            ? Icons.lock_outline
                                            : switch (tile.control) {
                                                MusicianControl.level => Icons.tune,
                                                MusicianControl.shortcut =>
                                                  tile.actions.isEmpty
                                                      ? Icons.call_made
                                                      : Icons.playlist_play,
                                                MusicianControl.mute => Icons.volume_off_outlined,
                                              },
                                        size: 20,
                                        color: accent,
                                      ),
                                    MusicianLabel(title),
                                    if (tile.control == MusicianControl.level)
                                      Expanded(
                                        child: Padding(
                                          padding: const EdgeInsets.symmetric(vertical: 12),
                                          child: Stack(
                                            alignment: Alignment.center,
                                            children: [
                                              Container(width: 5, color: p.well),
                                              Align(
                                                alignment: const Alignment(0, -.3),
                                                child: Container(
                                                  width: 35,
                                                  height: 20,
                                                  decoration: BoxDecoration(
                                                    color: accent,
                                                    borderRadius: BorderRadius.circular(6),
                                                  ),
                                                  child: Icon(
                                                    Icons.drag_handle,
                                                    size: 18,
                                                    color: p.onAccent,
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ),
                                        ),
                                      ),
                                    MusicianLabel(
                                      !valid
                                          ? 'Unavailable'
                                          : tile.control == MusicianControl.mute
                                          ? 'CH MUTE'
                                          : tile.actions.isNotEmpty
                                          ? tile.actionCaption(widget.catalog.mixes['main']?.name ?? 'Main')
                                          : mix,
                                      secondary: true,
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          );
                        },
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
  }
}

class _ChooseTile extends StatefulWidget {
  final int x, y;
  final int? index;
  final MusicianLayout layout;
  final MusicianCatalog catalog;
  final Map<String, String> names;
  const _ChooseTile({
    required this.x,
    required this.y,
    required this.index,
    required this.layout,
    required this.catalog,
    required this.names,
  });
  @override
  State<_ChooseTile> createState() => _ChooseTileState();
}

class _ChooseTileState extends State<_ChooseTile> {
  final label = TextEditingController();
  late MusicianControl control;
  late String mix;
  String? strip;
  late int width, height;
  List<LayerTarget> steps = const [];
  LayerActionMenu? menu;
  bool inspecting = false;

  Iterable<String> get sources => control == MusicianControl.mute
      ? widget.catalog.mutes
      : widget.catalog.mixes[mix]?.sources ?? const <String>{};

  Map<String, String> _labels(Map<String, String> items) {
    final counts = <String, int>{};
    for (final value in items.values) {
      final name = value.trim().toLowerCase();
      counts[name] = (counts[name] ?? 0) + 1;
    }
    return items.map((key, value) {
      final name = value.trim();
      if (name.isEmpty) return MapEntry(key, key);
      final duplicate = counts[name.toLowerCase()]! > 1;
      return MapEntry(key, duplicate && name != key ? '$name · $key' : name);
    });
  }

  @override
  void initState() {
    super.initState();
    final saved = widget.index == null ? null : widget.layout.tiles[widget.index!];
    label.text = saved?.caption ?? '';
    mix = saved?.mix ?? widget.catalog.activeMix ?? widget.catalog.mixes.keys.firstOrNull ?? '';
    width = saved?.width ?? 1;
    height = saved?.height ?? 1;
    if (saved != null) {
      control = saved.control;
      strip = saved.strip;
      steps = saved.actions;
      if (control == MusicianControl.shortcut) _inspect();
    } else {
      _change(MusicianControl.level);
      if (strip == null || !widget.layout.fits(tile)) {
        _change(MusicianControl.shortcut);
        height = 1;
      }
    }
  }

  Future<void> _inspect() async {
    if (menu != null || inspecting) return;
    inspecting = true;
    final result = await widget.catalog.inspectActions?.call();
    if (mounted) setState(() => menu = result ?? const LayerActionMenu.disabled());
  }

  void _change(MusicianControl next) {
    control = next;
    if (next == MusicianControl.mute) mix = 'main';
    if (!widget.catalog.mixes.containsKey(mix)) {
      mix = widget.catalog.mixes.keys.firstOrNull ?? '';
    }
    if (control == MusicianControl.shortcut) {
      strip = null;
      _inspect();
    } else if (!sources.contains(strip)) {
      strip = sources.firstOrNull;
    }
    height = math.max(height, control == MusicianControl.level ? 3 : 1);
  }

  @override
  void dispose() {
    label.dispose();
    super.dispose();
  }

  MusicianTile get tile => MusicianTile(
    control: control,
    mix: mix,
    strip: strip,
    caption: control == MusicianControl.shortcut ? label.text.trim() : '',
    actions: control == MusicianControl.shortcut ? steps : const [],
    x: widget.x,
    y: widget.y,
    width: width,
    height: height,
  );

  Widget _picker(
    String title,
    Map<String, String> choices,
    String? value,
    ValueChanged<String> change,
  ) => DropdownButtonFormField<String>(
    key: ValueKey((title, mix, control)),
    initialValue: choices.containsKey(value) ? value : null,
    isExpanded: true,
    decoration: InputDecoration(labelText: title),
    hint: const Text('Unavailable'),
    items: [
      for (final item in choices.entries)
        DropdownMenuItem(
          value: item.key,
          child: Text(item.value, maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
    ],
    onChanged: (key) {
      if (key != null) setState(() => change(key));
    },
  );

  Widget _size(String name, int value, int min, int max, ValueChanged<int> change) => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      ConsoleIconButton(label: 'Reduce $name', onPressed: value > min ? () => setState(() => change(value - 1)) : null, child: const Icon(Icons.remove)),
      Text('$value', style: mixerType(context, 16)),
      ConsoleIconButton(label: 'Increase $name', onPressed: value < max ? () => setState(() => change(value + 1)) : null, child: const Icon(Icons.add)),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final available = widget.catalog.supports(tile);
    final fits = widget.layout.fits(tile, replacing: widget.index);
    final button = control == MusicianControl.shortcut;
    final allowed = !button || steps.isEmpty || menu?.accepts(steps) == true;
    final mute = control == MusicianControl.mute;
    return SafeArea(
      child: SingleChildScrollView(
        padding: EdgeInsets.fromLTRB(16, 0, 16, MediaQuery.viewInsetsOf(context).bottom + 12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Wrap(
              spacing: 8,
              children: [
                for (final kind in MusicianControl.values)
                  ChoiceChip(
                    selected: control == kind,
                    onSelected: kind == MusicianControl.mute && widget.catalog.mutes.isEmpty
                        ? null
                        : (_) => setState(() {
                            height = 1;
                            _change(kind);
                          }),
                    label: Text(switch (kind) {
                      MusicianControl.level => 'Fader',
                      MusicianControl.mute => 'Mute',
                      MusicianControl.shortcut => 'Button',
                    }),
                  ),
              ],
            ),
            const SizedBox(height: 12),
            if (!mute) ...[
              _picker(
                'Mix',
                _labels({for (final e in widget.catalog.mixes.entries) e.key: e.value.name}),
                mix,
                (key) {
                  mix = key;
                  _change(control);
                },
              ),
              const SizedBox(height: 12),
            ],
            _picker(
              button ? 'Focus' : 'Channel',
              {
                if (button) '': 'Mix only',
                ..._labels({for (final key in sources) key: widget.names[key] ?? key}),
              },
              strip ?? '',
              (key) => strip = key.isEmpty ? null : key,
            ),
            if (button) ...[
              TextField(
                controller: label,
                maxLength: 32,
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(labelText: 'Button name', counterText: ''),
              ),
              if (widget.catalog.inspectActions != null || steps.isNotEmpty)
                LayerStepEditor(
                main: widget.catalog.mixes['main']?.name ?? 'Main',
                menu: menu,
                steps: steps,
                names: widget.names,
                onChanged: (next) => setState(() => steps = next),
              ),
            ],
            if (mute)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text('Mutes all mixes', style: mixerType(context, 14, color: p.amber)),
              ),
            const SizedBox(height: 12),
            Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                _size('width', width, 1, MusicianLayout.columns - widget.x, (v) => width = v),
                const Icon(Icons.close, size: 15),
                _size(
                  'height',
                  height,
                  tile.minimumHeight,
                  MusicianLayout.maxRows - widget.y,
                  (v) => height = v,
                ),
              ],
            ),
            if (!available || !fits)
              Text(
                !available ? 'Choose an available mix and channel.' : 'Needs more space',
                style: mixerType(context, 14, color: p.amber),
              ),
            const SizedBox(height: 8),
            Row(
              children: [
                if (widget.index != null)
                  ConsoleIconButton(label: 'Remove control', onPressed: () => Navigator.pop(context, (tile: null)), child: const Icon(Icons.delete_outline)),
                const Spacer(),
                ConsoleButton(label: 'Cancel', variant: ConsoleButtonVariant.quiet, onPressed: () => Navigator.pop(context)),
                ConsoleButton(label: 'Done', variant: ConsoleButtonVariant.primary, onPressed: !available || !fits || !allowed
                      ? null
                      : () => Navigator.pop(context, (tile: tile))),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
