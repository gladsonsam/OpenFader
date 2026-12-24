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
    title: 'Presets',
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
    replaces: () => _replaces(store, channel),
    load: (preset) async {
      await store.loadChain(preset, channel);
      _afterLoad = store.rack.undo;
    },
  ),
);

/// The step that undo would take back right after a preset was loaded. While it
/// is the same nothing was changed since, and another preset loses nothing.
String? _afterLoad;

/// Whether loading a preset on [channel] has to be asked for.
bool _replaces(PluginStore store, int channel) {
  final chain = store.rack.chainOn(channel);
  final live =
      store.rack.scope == const PluginScope.inputs() &&
      (chain?.channels ?? [channel]).any(
        (input) => store.inserts.state?.on(input)?.on == true,
      );
  return live ||
      chain != null &&
          chain.slots.isNotEmpty &&
          (_afterLoad == null || store.rack.undo != _afterLoad);
}

class _PluginPresets extends StatefulWidget {
  final PluginStore store;
  final String title, detail;
  final PluginPresetKind kind;
  final String? slot;
  final bool Function()? canSave;

  /// Whether it takes the place of something that is worth a question.
  final bool Function()? replaces;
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
    this.replaces,
  });

  @override
  State<_PluginPresets> createState() => _PluginPresetsState();
}

class _PluginPresetsState extends State<_PluginPresets> {
  List<PluginPreset>? _presets;
  String? _error;

  /// The names of the plugins on this computer. Null while not known.
  Set<String>? _installed;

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
      final installed = widget.kind == PluginPresetKind.plugin
          ? null
          : {for (final plugin in await widget.store.catalog()) plugin.name};
      if (!mounted) return;
      setState(() {
        _error = null;
        _installed = installed;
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

  /// Saves what is there now under the name of [preset].
  Future<void> _replace(PluginPreset preset) async {
    final sure = await showConsoleConfirmation(
      context,
      title: 'Replace preset?',
      message: '“${preset.name}” gets the settings that are used now.',
      confirmLabel: 'Replace preset',
      danger: true,
    );
    if (!sure || !mounted) return;
    setState(() => _busy = preset.id);
    await changePlugins(context, () async => widget.save(preset.name, true));
    if (!mounted) return;
    setState(() => _busy = null);
    await _read();
  }

  Future<void> _load(PluginPreset preset) async {
    if (_busy != null) return;
    if (widget.replaces?.call() == true) {
      final sure = await showConsoleConfirmation(
        context,
        title: 'Replace the plugins?',
        message: '“${preset.name}” takes their place on ${widget.detail}.',
        confirmLabel: 'Load',
      );
      if (!sure || !mounted) return;
    }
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
      message: '“${preset.name}” cannot be brought back.',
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
      note: PluginNote(warning: widget.store.problem, detail: widget.detail),
      busy: _saving || _busy != null,
      keys: [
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
        icon: Icons.bookmark_border,
        framed: false,
      );
    }
    return ConsoleSections(
      children: [
        Expanded(
          child: PluginList(
            count: presets.length,
            row: (context, index) => _row(presets[index]),
          ),
        ),
      ],
    );
  }

  Widget _row(PluginPreset preset) {
    final free = _busy == null;
    final canSave = widget.canSave?.call() != false;
    final installed = _installed;
    final missing = [
      if (installed != null)
        for (final plugin in preset.plugins)
          if (!installed.contains(plugin)) plugin,
    ];
    final actions = [
      if (canSave)
        ConsoleMoreAction(
          'Replace',
          Icons.save_outlined,
          (_) => _replace(preset),
        ),
      ConsoleMoreAction('Delete', Icons.delete_outline, (_) => _delete(preset)),
    ];
    return PluginRow(
      key: ValueKey(preset.id),
      selected: preset.id == _busy,
      onTap: free ? () => _load(preset) : null,
      menu: () => free ? actions : const [],
      padding: const EdgeInsets.only(left: AppDesign.spaceMd),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: Semantics(
              button: true,
              label: [
                'Load ${preset.name}',
                if (missing.isNotEmpty) 'not installed: ${missing.join(', ')}',
              ].join(', '),
              excludeSemantics: true,
              child: PluginTitle(
                title: preset.name,
                role: ConsoleTextRole.controlLabel,
                detail: widget.kind == PluginPresetKind.plugin
                    ? null
                    : missing.isEmpty
                    ? preset.plugins.join(', ')
                    : 'Not installed: ${missing.join(', ')}',
                tone: missing.isEmpty
                    ? ConsoleTextTone.muted
                    : ConsoleTextTone.warning,
              ),
            ),
          ),
          ConsoleMoreKey(label: 'More for ${preset.name}', actions: actions),
        ],
      ),
    );
  }
}
