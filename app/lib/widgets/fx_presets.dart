import 'package:material_ui/material_ui.dart';

import '../core/fx_presets.dart';
import '../ui/console.dart';
import 'inline_feedback.dart';

class FxPresetActions extends StatelessWidget {
  final FxPresetStore store;
  final String target;
  const FxPresetActions({super.key, required this.store, required this.target});

  Future<void> _open(BuildContext anchor) async {
    final captured = store.captureFxPresetTarget(target);
    if (captured == null) {
      InlineFeedbackScope.show(
        anchor,
        'Complete verified FX values are unavailable for presets.',
      );
      return;
    }
    final action = await showAnchoredMenu<String>(anchor, [
      const PopupMenuItem(value: 'store', child: Text('Store')),
      const PopupMenuItem(value: 'library', child: Text('Recall / Manage')),
      const PopupMenuItem(value: 'copy', child: Text('Copy')),
      PopupMenuItem(
        value: 'paste',
        enabled: store.canPasteFxPreset(captured),
        child: const Text('Paste'),
      ),
      const PopupMenuItem<String>(
        enabled: false,
        child: Tooltip(
          message: 'Verified reset values are unavailable.',
          child: Text('Reset unavailable'),
        ),
      ),
    ]);
    if (!anchor.mounted || action == null) return;
    final changed = store.fxPresetTargetError(captured);
    if (changed != null) {
      InlineFeedbackScope.show(anchor, changed);
      return;
    }
    String? error;
    switch (action) {
      case 'store':
        final name = await showConsoleNameDialog(
          anchor,
          title: 'Store FX preset',
          confirmLabel: 'Store',
          maxLength: 64,
        );
        if (name == null) return;
        error = await store.saveFxPreset(captured, name);
      case 'library':
        await showAnchoredPopover<void>(
          anchor,
          (_) => _FxPresetLibrary(store: store, target: captured),
          width: AppDesign.dialogMaxWidth,
        );
        return;
      case 'copy':
        error = store.copyFxPreset(captured);
      case 'paste':
        error = await store.pasteFxPreset(captured);
    }
    if (anchor.mounted) {
      InlineFeedbackScope.show(
        anchor,
        error ??
            switch (action) {
              'copy' => 'FX copied.',
              'store' => 'FX preset stored.',
              _ => 'FX settings verified.',
            },
      );
    }
  }

  @override
  Widget build(BuildContext context) => Builder(
    builder: (anchor) => ConsoleButton(
      label: 'Presets',
      icon: Icons.folder_open,
      onPressed: () => _open(anchor),
    ),
  );
}

class _FxPresetLibrary extends StatefulWidget {
  final FxPresetStore store;
  final FxPresetTarget target;
  const _FxPresetLibrary({required this.store, required this.target});
  @override
  State<_FxPresetLibrary> createState() => _FxPresetLibraryState();
}

class _FxPresetLibraryState extends State<_FxPresetLibrary> {
  List<FxPreset> _rows = const [];
  bool _busy = false;
  String? _message;
  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final rows = await widget.store.loadFxPresets(widget.target);
      if (mounted) setState(() => _rows = rows);
    } catch (e) {
      if (mounted) setState(() => _message = e.toString());
    }
  }

  Future<void> _run(
    Future<String?> Function() action, {
    bool recall = false,
  }) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      final error = await action();
      if (!mounted) return;
      if (recall && error == null) {
        Navigator.of(context).pop();
        return;
      }
      setState(() => _message = error ?? 'Preset library updated.');
      if (error == null) await _load();
    } catch (e) {
      if (mounted) setState(() => _message = e.toString());
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _rename(FxPreset row) async {
    final name = await showConsoleNameDialog(
      context,
      title: 'Rename preset',
      confirmLabel: 'Rename',
      initialValue: row.name,
      maxLength: 64,
    );
    if (name != null && mounted) {
      await _run(
        () => widget.store.renameFxPreset(widget.target, row.id, name),
      );
    }
  }

  Future<void> _delete(FxPreset row) async {
    final confirmed = await showConsoleConfirmation(
      context,
      title: 'Delete preset',
      message: 'Delete ${row.name} from this device?',
      confirmLabel: 'Delete',
    );
    if (confirmed && mounted) {
      await _run(() => widget.store.deleteFxPreset(widget.target, row.id));
    }
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_busy,
    child: ListenableBuilder(
      listenable: widget.store,
      builder: (context, _) {
        final error = _busy
            ? null
            : widget.store.fxPresetTargetError(widget.target);
        final enabled = !_busy && error == null;
        return ConsolePanel(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight: MediaQuery.sizeOf(context).height * .65,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const ConsoleText(
                  'FX presets',
                  role: ConsoleTextRole.sectionTitle,
                ),
                const SizedBox(height: AppDesign.spaceSm),
                ConsoleFeedback(
                  message:
                      error ??
                      _message ??
                      (_busy ? 'Waiting for complete mixer readback…' : null),
                ),
                Flexible(
                  child: SingleChildScrollView(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final factory in [false, true]) ...[
                          ConsoleText(
                            factory ? 'Factory' : 'On this device',
                            role: ConsoleTextRole.controlLabel,
                          ),
                          if (!_rows.any((r) => r.factory == factory))
                            const ConsoleText(
                              'No presets',
                              tone: ConsoleTextTone.muted,
                            ),
                          for (final row in _rows.where(
                            (r) => r.factory == factory,
                          ))
                            Padding(
                              padding: const EdgeInsets.symmetric(
                                vertical: AppDesign.spaceXs,
                              ),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  ConsoleText(
                                    row.name,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                  ConsoleActionGroup(
                                    children: [
                                      ConsoleButton(
                                        label: 'Recall',
                                        icon: Icons.restore,
                                        onPressed: enabled
                                            ? () => _run(
                                                () =>
                                                    widget.store.recallFxPreset(
                                                      widget.target,
                                                      row,
                                                    ),
                                                recall: true,
                                              )
                                            : null,
                                      ),
                                      if (!factory) ...[
                                        ConsoleButton(
                                          label: 'Rename',
                                          icon: Icons.edit,
                                          onPressed: enabled
                                              ? () => _rename(row)
                                              : null,
                                        ),
                                        ConsoleButton(
                                          label: 'Delete',
                                          icon: Icons.delete_outline,
                                          onPressed: enabled
                                              ? () => _delete(row)
                                              : null,
                                        ),
                                      ],
                                    ],
                                  ),
                                ],
                              ),
                            ),
                          const SizedBox(height: AppDesign.spaceSm),
                        ],
                      ],
                    ),
                  ),
                ),
                ConsoleButton(
                  label: 'Close',
                  onPressed: _busy ? null : () => Navigator.of(context).pop(),
                ),
              ],
            ),
          ),
        );
      },
    ),
  );
}
