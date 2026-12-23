import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../core/fx_preset_store.dart';
import '../core/fx_presets.dart';
import '../ui/console.dart';
import 'inline_feedback.dart';

class FxPresetActions extends StatelessWidget {
  final FxPresetStore store;
  final String target;

  /// Part of a section row instead of a button of its own.
  final bool section;
  const FxPresetActions({
    super.key,
    required this.store,
    required this.target,
    this.section = false,
  });

  Future<void> _open(BuildContext anchor) async {
    final captured = store.captureFxPresetTarget(target);
    if (captured == null) {
      InlineFeedbackScope.show(
        anchor,
        'Complete verified FX values are unavailable for presets.',
      );
      return;
    }
    // An effect without values has nothing to keep.
    final keeps = captured.slot?.fields.isEmpty != true;
    // Not every algorithm has a known start.
    final resets =
        captured.canReset &&
        (captured.slot != null ? keeps : store.resetFxError(captured) == null);
    final action = await showAnchoredMenu<String>(anchor, [
      if (keeps)
        PopupMenuItem(
          value: 'store',
          enabled: store.fxPresetCaptureError(captured) == null,
          child: Tooltip(
            message: store.fxPresetCaptureError(captured) ?? '',
            child: const Text('Store'),
          ),
        ),
      const PopupMenuItem(value: 'library', child: Text('Recall / Manage')),
      if (keeps)
        PopupMenuItem(
          value: 'copy',
          enabled: store.fxPresetCaptureError(captured) == null,
          child: Tooltip(
            message: store.fxPresetCaptureError(captured) ?? '',
            child: const Text('Copy'),
          ),
        ),
      PopupMenuItem(
        value: 'paste',
        enabled: store.canPasteFxPreset(captured),
        child: const Text('Paste'),
      ),
      if (resets)
        PopupMenuItem<String>(
          value: 'reset',
          enabled: store.resetFxError(captured) == null,
          child: Tooltip(
            message: store.resetFxError(captured) ?? 'Reset this FX slot.',
            child: const Text('Reset'),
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
        final rows = await store
            .loadFxPresets(captured)
            .catchError((Object _) => const <FxPreset>[]);
        if (!anchor.mounted) return;
        final name = await showConsoleNameDialog(
          anchor,
          taken: _names(rows),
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
      case 'reset':
        final confirmed = await showAnchoredPopover<bool>(
          anchor,
          (context) => ConsolePanel(
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const ConsoleText(
                    'Reset FX',
                    role: ConsoleTextRole.sectionTitle,
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                  ConsoleText(
                    captured.slot == null
                        ? 'Restore native reset values and select None for this FX slot?'
                        : 'Load the default settings of this effect? Power, '
                              'freeze, solo and link controls do not change.',
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                  ConsoleActionGroup(
                    children: [
                      ConsoleButton(
                        label: 'Cancel',
                        onPressed: () => Navigator.of(context).pop(false),
                      ),
                      ConsoleButton(
                        label: 'Reset',
                        icon: Icons.restore,
                        onPressed: () => Navigator.of(context).pop(true),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
          width: AppDesign.dialogMaxWidth,
        );
        if (confirmed != true || !anchor.mounted) return;
        error = await store.resetFx(captured);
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
    builder: (anchor) => section
        ? ConsoleKey(
            section: true,
            label: 'Presets',
            icon: Icons.folder_open,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: () => _open(anchor),
          )
        : ConsoleButton(
            label: 'Presets',
            icon: Icons.folder_open,
            onPressed: () => _open(anchor),
          ),
  );
}

Iterable<String> _names(List<FxPreset> rows) => [
  for (final row in rows)
    if (!row.factory) row.name,
];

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
  bool _failed = false;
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
      if (mounted) {
        setState(() {
          _message = plainError(e);
          _failed = true;
        });
      }
    }
  }

  Future<void> _run(
    Future<String?> Function() action, {
    bool recall = false,
  }) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _failed = false;
      _message = null;
    });
    try {
      final error = await action();
      if (!mounted) return;
      if (recall && error == null) {
        Navigator.of(context).pop();
        return;
      }
      setState(() {
        _message = error ?? 'Preset library updated.';
        _failed = error != null;
      });
      if (error == null) await _load();
    } catch (e) {
      if (mounted) {
        setState(() {
          _message = plainError(e);
          _failed = true;
        });
      }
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
      taken: _names(_rows),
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
                  problem: error != null || _failed,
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
