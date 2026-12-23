import 'inline_feedback.dart';
import 'key_listen.dart';
import '../core/plain_error.dart';
import '../ui/console.dart';
import 'package:material_ui/material_ui.dart';

import '../core/output_presets.dart';
import '../core/output_processing.dart';
import '../core/processor_presets.dart';

/// Capture before opening the modal: selection changes cannot retarget it.
class OutputProcessorPresetActions extends StatelessWidget {
  final OutputProcessingStore store;
  final String surface;

  /// Keys beside these.
  final List<Widget> more;
  const OutputProcessorPresetActions(
      {super.key,
      required this.store,
      required this.surface,
      this.more = const []});

  @override
  Widget build(BuildContext context) =>
      InlineFeedbackScope(expand: false, builder: _build);

  Widget _build(BuildContext context) {
    final target = store.outputProcessingTarget;
    final listen = surface == 'output_comp' && target != null
        ? store.keyListenFor(target, gate: false)
        : null;
    final keys = ConsoleKeys(fill: true, leastWidth: AppDesign.touchTarget * 2, children: [
      ConsoleKey(
          expand: true,
          icon: Icons.folder_open,
          label: 'Presets',
          semanticLabel: 'Presets and paste',
          onPressed: () {
            final target = store.captureOutputPresetTarget(surface);
            if (target == null) {
              InlineFeedbackScope.show(context,
                  'Output presets are unavailable or settings are changing.');
              return;
            }
            showConsoleDialog<void>(
                context,
                barrierDismissible: false,
                builder: (_) =>
                    _OutputPresetLibrary(store: store, target: target));
          }),
      ConsoleKey(
          expand: true,
          icon: Icons.copy,
          label: 'Copy',
          semanticLabel: 'Copy processor',
          onPressed: () {
            final target = store.captureOutputPresetTarget(surface);
            final error = target == null
                ? 'Output presets are unavailable or settings are changing.'
                : store.copyOutputProcessor(target);
            InlineFeedbackScope.show(
                context,
                error ??
                    'Processor copied. Bypass states and global temperature stay unchanged.');
          }),
      ...more,
    ]);
    if (listen == null) return keys;
    return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          keys,
          Row(children: [
            const Expanded(
                child: ExcludeSemantics(
                    child: ConsoleText('Key listen',
                        tone: ConsoleTextTone.muted))),
            KeyListenButton(store: store, control: listen),
          ]),
        ]);
  }
}

class _OutputPresetLibrary extends StatefulWidget {
  final OutputProcessingStore store;
  final OutputPresetTarget target;
  const _OutputPresetLibrary({required this.store, required this.target});
  @override
  State<_OutputPresetLibrary> createState() => _OutputPresetLibraryState();
}

class _OutputPresetLibraryState extends State<_OutputPresetLibrary> {
  final _name = TextEditingController();
  List<ProcessorPreset> _presets = const [];
  bool _busy = false;
  bool _recalling = false;
  bool _recallSucceeded = false;
  OutputPresetTarget? _completedTarget;
  String? _message;

  @override
  void initState() {
    super.initState();
    _run(_load);
  }

  @override
  void dispose() {
    if (_recalling) widget.store.cancelOutputPresetRecall();
    _name.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    final presets = await widget.store.loadOutputPresets(widget.target);
    if (mounted) setState(() => _presets = presets);
  }

  Future<void> _run(Future<void> Function() work) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      await work();
    } catch (error) {
      if (mounted) setState(() => _message = plainError(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _save() => _run(() async {
        final error =
            await widget.store.saveOutputPreset(widget.target, _name.text);
        if (!mounted) return;
        setState(() => _message = error ?? 'Preset saved on this device.');
        if (error == null) await _load();
      });

  Future<void> _recall(String? id) => _run(() async {
        setState(() => _recalling = true);
        try {
          final result =
              await widget.store.recallOutputPreset(widget.target, id);
          if (mounted) {
            // Retain a post-success snapshot only for status checks. Actions
            // still require reopening; later peer/connection changes must
            // continue to display their real error rather than a success hint.
            final completed = result.error == null
                ? widget.store.captureOutputPresetTarget(widget.target.surface)
                : null;
            setState(() {
              _recallSucceeded = result.error == null;
              if (completed != null &&
                  completed.target == widget.target.target &&
                  completed.session == widget.target.session &&
                  completed.driver == widget.target.driver) {
                _completedTarget = completed;
              }
              _message = result.error ??
                  '${result.confirmed} of ${result.total} settings verified by mixer readback.';
            });
          }
        } finally {
          if (mounted) setState(() => _recalling = false);
        }
      });

  Future<void> _more(BuildContext anchor, ProcessorPreset preset) async {
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      PopupMenuItem(
          value: () => _rename(preset), child: const Text('Rename')),
      PopupMenuItem(
          value: () => _delete(preset), child: const Text('Delete')),
    ]);
    if (mounted) await action?.call();
  }

  Future<void> _rename(ProcessorPreset preset) => _run(() async {
        final name = await showConsoleNameDialog(context,
            title: 'Rename preset',
            initialValue: preset.name,
            taken: [
              for (final other in _presets)
                if (!other.isFactory) other.name
            ],
            maxLength: kProcessorPresetMaxNameLength,
            confirmLabel: 'Rename');
        if (!mounted || name == null) return;
        final error = await widget.store
            .renameOutputPreset(widget.target, preset.id, name);
        if (error != null) throw StateError(error);
        await _load();
      });

  Future<void> _delete(ProcessorPreset preset) => _run(() async {
        final confirmed = await showConsoleConfirmation(context,
            title: 'Delete preset?',
            message: preset.name,
            confirmLabel: 'Delete',
            danger: true);
        if (confirmed != true) return;
        final error =
            await widget.store.deleteOutputPreset(widget.target, preset.id);
        if (error != null) throw StateError(error);
        await _load();
      });

  @override
  Widget build(BuildContext context) => PopScope(
      canPop: !_busy,
      child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final error = _recalling
                ? null
                : widget.store
                    .outputPresetTargetError(_completedTarget ?? widget.target);
            final enabled = !_busy && !_recallSucceeded && error == null;
            final mode = widget.store.outputEqSelector?.control;
            final graphic = mode != null && widget.target.controls.contains(mode);
            return ConsoleDialog(
                scrollable: false,
                title: '${widget.target.kind!.label}, ${widget.target.name}',
                content: SizedBox(
                    width: 520,
                    child: SingleChildScrollView(
                        child: Column(
                            mainAxisSize: MainAxisSize.min,
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                          Text(graphic
                              ? mode.members.length > 1
                                  ? 'Gains and mode · Both outputs'
                                  : 'Gains and mode only'
                              : 'Processor only · Bypass unchanged'),
                          const SizedBox(height: 12),
                          ConsoleFeedback(
                              message: error ??
                                  _message ??
                                  (_recallSucceeded
                                      ? 'Reopen presets to use the updated processor state.'
                                      : _recalling
                                          ? 'Stop keeps applied changes.'
                                          : null)),
                          ConsoleBusyBar(busy: _busy),
                          TextField(
                              controller: _name,
                              enabled: enabled,
                              maxLength: kProcessorPresetMaxNameLength,
                              decoration: const InputDecoration(
                                  labelText: 'Preset name')),
                          ConsoleActionGroup(children: [
                            ConsoleButton(
                                label: 'Save current',
                                onPressed: enabled ? _save : null),
                            if (widget.store.hasOutputProcessorClipboard)
                              ConsoleButton(
                                  label: 'Paste processor',
                                  onPressed:
                                      enabled ? () => _recall(null) : null),
                          ]),
                          if (_presets.isNotEmpty) ...[
                            const SizedBox(height: AppDesign.spaceMd),
                            ConsoleSections(children: [
                              for (final preset in _presets)
                                Padding(
                                  padding: AppDesign.controlPadding,
                                  child: Row(
                                      spacing: AppDesign.spaceSm,
                                      children: [
                                        Expanded(
                                            child: ConsoleText(preset.name,
                                                maxLines: 2,
                                                overflow:
                                                    TextOverflow.ellipsis)),
                                        ConsoleKey(
                                            label: 'Recall',
                                            semanticLabel:
                                                'Recall ${preset.name}',
                                            onPressed: enabled
                                                ? () => _recall(preset.id)
                                                : null),
                                        Builder(
                                            builder: (anchor) => ConsoleKey(
                                                label: 'More',
                                                horizontalPadding: AppDesign.spaceSm,
                                                glyph: const Icon(Icons.more_horiz, size: AppDesign.iconSize),
                                                semanticLabel:
                                                    'More for ${preset.name}',
                                                onPressed: enabled
                                                    ? () =>
                                                        _more(anchor, preset)
                                                    : null)),
                                      ]),
                                ),
                            ]),
                          ],
                        ]))),
                actions: [
                  if (_recalling)
                    ConsoleButton(
                        label: 'Cancel recall',
                        size: ConsoleButtonSize.regular,
                        onPressed: () {
                          widget.store.cancelOutputPresetRecall();
                          setState(() => _message =
                              'Cancellation requested. An in-flight setting may still complete.');
                        }),
                  ConsoleButton(
                      label: 'Close',
                      size: ConsoleButtonSize.regular,
                      onPressed: _busy ? null : () => Navigator.pop(context)),
                ]);
          }));
}
