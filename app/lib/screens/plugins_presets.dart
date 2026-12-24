import 'package:material_ui/material_ui.dart';

import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

/// Saved settings of one plugin.
Future<void> showPluginPresets(
  BuildContext context,
  PluginStore store,
  PluginSlot slot,
) => showConsoleDialog<void>(
  context,
  builder: (_) => _PluginPresets(
    store: store,
    title: 'Plugin presets',
    detail: slot.plugin.name,
    kind: PluginPresetKind.plugin,
    slot: slot.id,
    save: (name, replace) => store.savePlugin(name, slot.id, replace: replace),
    load: (preset) => store.loadPlugin(preset, slot.id),
  ),
);

/// Saved chains. Loading one replaces the plugins on [channel].
Future<void> showChainPresets(
  BuildContext context,
  PluginStore store, {
  required int channel,
  required String name,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _PluginPresets(
    store: store,
    title: 'Channel presets',
    detail: name,
    kind: PluginPresetKind.chain,
    canSave: () => store.rack.chainOn(channel)?.slots.isNotEmpty == true,
    save: (preset, replace) {
      final chain = store.rack.chainOn(channel);
      if (chain == null) {
        throw const PluginFailure('There are no plugins on this channel.');
      }
      return store.saveChain(preset, chain.id, replace: replace);
    },
    load: (preset) => store.loadChain(preset, channel),
  ),
);

class _PluginPresets extends StatefulWidget {
  final PluginStore store;
  final String title, detail;
  final PluginPresetKind kind;
  final String? slot;
  final bool Function()? canSave;
  final Future<void> Function(String name, bool replace) save;
  final Future<void> Function(String preset) load;
  const _PluginPresets({
    required this.store,
    required this.title,
    required this.detail,
    required this.kind,
    required this.save,
    required this.load,
    this.slot,
    this.canSave,
  });

  @override
  State<_PluginPresets> createState() => _PluginPresetsState();
}

class _PluginPresetsState extends State<_PluginPresets> {
  List<PluginPreset>? _presets;
  String? _error;

  /// The preset that is being loaded or deleted.
  String? _busy;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    _read();
  }

  Future<void> _read() async {
    try {
      final presets = await widget.store.presets(slot: widget.slot);
      if (!mounted) return;
      setState(() {
        _error = null;
        _presets = [
          for (final preset in presets)
            if (preset.kind == widget.kind) preset,
        ];
      });
    } on PluginFailure catch (failure) {
      if (mounted) setState(() => _error = failure.message);
    }
  }

  void _readAgain() {
    setState(() {
      _error = null;
      _presets = null;
    });
    _read();
  }

  Future<void> _save() async {
    final entered = await showConsoleNameDialog(
      context,
      title: 'Save preset',
      confirmLabel: 'Save',
      fieldLabel: 'Name',
      maxLength: 120,
    );
    final name = entered?.trim() ?? '';
    if (!mounted || name.isEmpty) return;
    final replace = _presets?.any((preset) => preset.name == name) == true;
    if (replace) {
      final sure = await showConsoleConfirmation(
        context,
        title: 'Replace preset?',
        message: 'There is already a preset named “$name”.',
        confirmLabel: 'Replace preset',
        danger: true,
      );
      if (!sure || !mounted) return;
    }
    setState(() => _saving = true);
    final done = await changePlugins(
      context,
      () async => widget.save(name, replace),
    );
    if (!mounted) return;
    setState(() => _saving = false);
    if (done) await _read();
  }

  Future<void> _load(PluginPreset preset) async {
    setState(() => _busy = preset.id);
    final done = await changePlugins(context, () => widget.load(preset.id));
    if (!mounted) return;
    setState(() => _busy = null);
    if (done) Navigator.pop(context);
  }

  Future<void> _delete(PluginPreset preset) async {
    final sure = await showConsoleConfirmation(
      context,
      title: 'Delete preset?',
      message: '“${preset.name}” is deleted for good. This cannot be undone.',
      confirmLabel: 'Delete preset',
      danger: true,
    );
    if (!sure || !mounted) return;
    setState(() => _busy = preset.id);
    final done = await changePlugins(
      context,
      () => widget.store.deletePreset(preset.id),
    );
    if (!mounted) return;
    setState(() => _busy = null);
    if (done) await _read();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) => PluginDialog(
      title: widget.title,
      detail: widget.detail,
      store: widget.store,
      busy: _saving || _busy != null,
      actions: [
        ConsoleKey(
          label: 'Save preset',
          icon: Icons.add,
          expand: true,
          onPressed: _saving || widget.canSave?.call() == false ? null : _save,
          unavailableReason: _saving
              ? 'The preset is being saved.'
              : 'There are no plugins on this channel.',
        ),
      ],
      child: _list(),
    ),
  );

  Widget _list() {
    if (_error case final error?) {
      return ConsoleStatus(
        label: 'Presets could not be read',
        detail: error,
        icon: Icons.warning_amber_outlined,
        framed: false,
        action: ConsoleKey(label: 'Try again', onPressed: _readAgain),
      );
    }
    final presets = _presets;
    if (presets == null) {
      return const ConsoleStatus(
        label: 'Reading presets',
        loading: true,
        framed: false,
      );
    }
    if (presets.isEmpty) {
      return ConsoleStatus(
        label: 'No presets yet',
        detail: widget.kind == PluginPresetKind.chain
            ? 'A channel preset holds all its plugins and their settings.'
            : 'A preset holds the settings of this plugin.',
        icon: Icons.bookmark_border,
        framed: false,
      );
    }
    return PluginSurface(
      child: PluginList(
        count: presets.length,
        row: (context, index) {
          final preset = presets[index];
          final free = _busy == null;
          return PluginRow(
            key: ValueKey(preset.id),
            child: Row(
              spacing: AppDesign.spaceSm,
              children: [
                Expanded(
                  child: PluginTitle(
                    title: preset.name,
                    role: ConsoleTextRole.controlLabel,
                    detail: widget.kind == PluginPresetKind.chain
                        ? preset.plugins.join(', ')
                        : null,
                  ),
                ),
                ConsoleKey(
                  label: 'Load',
                  semanticLabel: 'Load ${preset.name}',
                  onPressed: free ? () => _load(preset) : null,
                  unavailableReason: 'Another preset is being changed.',
                ),
                ConsoleIconButton(
                  label: 'Delete ${preset.name}',
                  onPressed: free ? () => _delete(preset) : null,
                  child: const Icon(Icons.delete_outline),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}
