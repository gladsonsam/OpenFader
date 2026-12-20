import 'package:material_ui/material_ui.dart';

import '../../core/mix_copy.dart';
import '../../core/monitor_preset.dart';
import '../../core/monitor_preset_store.dart';
import '../../ui/console.dart';
import '../design.dart';
import 'mix_copy.dart';

Future<void> showMonitorPresets(
  BuildContext context,
  MonitorPresetStore store,
  MixCopyMenu menu,
) => showDialog<void>(
  context: context,
  barrierDismissible: false,
  builder: (_) => _Presets(store, menu),
);

enum _Action { export, rename, delete }

class _Presets extends StatefulWidget {
  final MonitorPresetStore store;
  final MixCopyMenu menu;
  const _Presets(this.store, this.menu);

  @override
  State<_Presets> createState() => _PresetsState();
}

class _PresetsState extends State<_Presets> {
  MonitorPresetStore get store => widget.store;
  MixCopyMenu get menu => widget.menu;
  List<SavedMonitorPreset> items = const [];
  bool busy = false;
  bool _reviewing = false;
  String? warning;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  Future<void> _reload([Future<void> Function()? edit]) async {
    if (busy || !mounted) return;
    setState(() {
      busy = true;
      warning = null;
    });
    try {
      try {
        if (edit != null) await edit();
      } on MixCopyException catch (e) {
        if (mounted) setState(() => warning = e.message);
      }
      if (!mounted) return;
      final next = await store.monitorPresets(menu);
      if (mounted) setState(() => items = next);
    } on MixCopyException catch (e) {
      if (mounted) {
        setState(() {
          items = const [];
          warning = e.message;
        });
      }
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> _importFile() async {
    final displayed = items;
    await _reload(() async {
      final file = await store.pickMonitorPreset(menu);
      if (!mounted || file == null || !store.monitorPresetsCurrent(menu)) {
        return;
      }
      final names = displayed.map((item) => item.name.toLowerCase()).toSet();
      var initial = file.name;
      for (var index = 2; names.contains(initial.toLowerCase()); index++) {
        final suffix = ' ($index)';
        var stem = file.name;
        while (stem.length + suffix.length > kMonitorPresetMaxNameLength) {
          stem = stem.characters.skipLast(1).toString();
        }
        initial = '$stem$suffix';
      }
      final name = await showConsoleNameDialog(
        context,
        title: 'Import preset',
        fieldLabel: 'Preset name',
        confirmLabel: 'Import',
        initialValue: initial,
        maxLength: kMonitorPresetMaxNameLength,
      );
      if (!mounted || name == null) return;
      await store.importMonitorPreset(menu, displayed, file, name);
    });
  }

  Future<void> _name([SavedMonitorPreset? saved]) async {
    final name = await showConsoleNameDialog(
      context,
      title: saved == null ? 'Save mix' : 'Rename preset',
      initialValue: saved?.name ?? '',
      fieldLabel: 'Preset name',
      confirmLabel: saved == null ? 'Save' : 'Rename',
      maxLength: kMonitorPresetMaxNameLength,
    );
    if (!mounted || name == null || name.trim() == saved?.name) return;
    await _reload(
      () => saved == null
          ? store.saveMonitorPreset(menu, name)
          : store.renameMonitorPreset(menu, saved, name),
    );
  }

  Future<void> _edit(SavedMonitorPreset item, _Action action) async {
    if (busy || !mounted || !store.monitorPresetsCurrent(menu)) return;
    if (action == _Action.export) {
      final displayed = items;
      return _reload(() => store.exportMonitorPreset(menu, displayed, item));
    }
    if (action == _Action.rename) return _name(item);
    final approved = await showConsoleConfirmation(
      context,
      title: 'Delete preset?',
      message: item.name,
      danger: true,
      confirmLabel: 'Delete',
    );
    if (mounted && approved) {
      await _reload(() => store.deleteMonitorPreset(menu, item));
    }
  }

  Future<void> _review(SavedMonitorPreset item) async {
    if (_reviewing || busy || !store.monitorPresetsCurrent(menu)) return;
    setState(() => _reviewing = true);
    try {
      await showMixCopy(
        context,
        store,
        menu,
        preset: (
          name: item.name,
          read: () => store.previewMonitorPreset(menu, item),
        ),
      );
    } finally {
      store.clearMixPreview(menu);
      if (mounted) setState(() => _reviewing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_reviewing) return const SizedBox.shrink();
    final outputs = menu.mixes[menu.source]!;
    final p = ConsolePalette.of(context);
    return ListenableBuilder(
      listenable: store,
      builder: (context, _) {
        final current = store.monitorPresetsCurrent(menu);
        final enabled = !busy && current;
        final notice = current ? warning : 'Mix changed. Reopen presets.';
        return PopScope(
          canPop: !busy,
          child: Dialog(
            backgroundColor: p.panel,
            insetPadding: const EdgeInsets.all(16),
            shape: const RoundedRectangleBorder(
              borderRadius: AppDesign.radius,
            ),
            clipBehavior: Clip.antiAlias,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 396, maxHeight: 520),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Padding(
                    padding: const EdgeInsets.only(left: 14, right: 4),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Presets · ${menu.shortTitle(outputs)}',
                            semanticsLabel: 'Presets · ${menu.title(outputs)}',
                            style: mixerType(
                              context,
                              16,
                              weight: FontWeight.w600,
                            ),
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        IconButton(
                          tooltip: 'Import preset',
                          icon: const Icon(Icons.file_open_outlined, size: 20),
                          onPressed: enabled ? _importFile : null,
                        ),
                        IconButton(
                          tooltip: 'Close',
                          icon: const Icon(Icons.close),
                          onPressed: busy ? null : () => Navigator.pop(context),
                        ),
                      ],
                    ),
                  ),
                  if (busy)
                    LinearProgressIndicator(color: p.accent, minHeight: 2)
                  else
                    Divider(height: 1, color: p.line),
                  if (notice != null)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(14, 10, 14, 0),
                      child: Semantics(
                        liveRegion: true,
                        child: Text(
                          notice,
                          style: mixerType(context, 14, color: p.amber),
                        ),
                      ),
                    ),
                  if (current && items.isNotEmpty)
                    Flexible(
                      child: ListView.builder(
                        shrinkWrap: true,
                        itemCount: items.length,
                        itemBuilder: (context, index) {
                          final item = items[index];
                          return Row(
                            key: ValueKey(item.id),
                            children: [
                              Expanded(
                                child: Semantics(
                                  button: true,
                                  child: InkWell(
                                    onTap: enabled ? () => _review(item) : null,
                                    child: Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        14,
                                        14,
                                        6,
                                        14,
                                      ),
                                      child: Row(
                                        children: [
                                          SizedBox(
                                            width: 76,
                                            height: 24,
                                            child: CustomPaint(
                                              painter: _Levels(
                                                menu,
                                                item.preset,
                                                p,
                                              ),
                                            ),
                                          ),
                                          const SizedBox(width: 14),
                                          Expanded(
                                            child: Text(
                                              item.name,
                                              maxLines: 2,
                                              overflow: TextOverflow.ellipsis,
                                              style: mixerType(context, 15),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                              PopupMenuButton<_Action>(
                                key: ObjectKey(item),
                                tooltip: 'Edit ${item.name}',
                                enabled: enabled,
                                icon: const Icon(Icons.more_horiz),
                                color: p.panel,
                                onSelected: (action) => _edit(item, action),
                                itemBuilder: (_) => [
                                  const PopupMenuItem(
                                    value: _Action.export,
                                    child: Text('Export…'),
                                  ),
                                  const PopupMenuItem(
                                    value: _Action.rename,
                                    child: Text('Rename'),
                                  ),
                                  PopupMenuItem(
                                    value: _Action.delete,
                                    child: Text(
                                      'Delete',
                                      style: mixerType(
                                        context,
                                        15,
                                        color: p.mute,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ],
                          );
                        },
                      ),
                    ),
                  if (current)
                    Padding(
                      padding: const EdgeInsets.all(10),
                      child: SizedBox(
                        width: double.infinity,
                        child: FilledButton.icon(
                          onPressed: enabled ? () => _name() : null,
                          icon: const Icon(Icons.add, size: 18),
                          label: const Text('Save current mix'),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// A level overview in provider dB. Silent sends keep their channel position.
class _Levels extends CustomPainter {
  final MixCopyMenu menu;
  final MonitorPreset data;
  final ConsolePalette palette;
  const _Levels(this.menu, this.data, this.palette);

  @override
  void paint(Canvas canvas, Size size) {
    final step = size.width / data.rows.length;
    final paint = Paint()..strokeWidth = (step * .65).clamp(.5, 5);
    for (final (index, row) in data.rows.indexed) {
      final x = (index + .5) * step;
      final db = row.db;
      final fraction = db == null
          ? 0.0
          : (db - menu.minDb) / (menu.maxDb - menu.minDb);
      final height = db == null
          ? 1.0
          : 3 + (size.height - 3) * fraction.clamp(0.0, 1.0);
      paint.color = db == null ? palette.mutedText : palette.accent;
      canvas.drawLine(
        Offset(x, size.height),
        Offset(x, size.height - height),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_Levels old) =>
      data != old.data || menu != old.menu || palette != old.palette;
}
