import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../core/mixer_name.dart';
import '../ui/console.dart';

class MixerIdentityRow extends StatelessWidget {
  final MixerNameStore store;

  /// What it was called, while it is away.
  final ({String name, String model, bool renames})? kept;
  const MixerIdentityRow({super.key, required this.store, this.kept});

  @override
  Widget build(BuildContext context) {
    final kept = this.kept;
    final name = kept?.name ?? store.currentMixerName;
    final model = kept?.model ?? store.currentMixerModel;
    final offered = kept?.renames ?? store.mixerNameOffered;
    final reason = offered && kept == null ? store.mixerNameUnavailable : null;
    return ConsolePreferenceRow(
      label: name.isEmpty ? 'Mixer name' : name,
      description: reason ?? (model.isEmpty || model == name ? null : model),
      endAir: offered ? AppDesign.keyAir : 0,
      inset: AppDesign.spaceLg,
      minHeight: ConsoleLinkRow.heightOf(context),
      trailing: !offered ? const SizedBox.shrink() : ConsoleIconButton(
        label: 'Rename mixer',
        onPressed: reason != null || kept != null
            ? null
            : () => showConsoleDialog<void>(context,
                barrierDismissible: false,
                builder: (_) => _MixerNameDialog(store),
              ),
        child: Icon(
          Icons.edit_outlined,
          size: AppDesign.iconSize,
          color: ConsolePalette.of(context).mutedText,
        ),
      ),
    );
  }
}

class _MixerNameDialog extends StatefulWidget {
  final MixerNameStore store;
  const _MixerNameDialog(this.store);

  @override
  State<_MixerNameDialog> createState() => _MixerNameDialogState();
}

class _MixerNameDialogState extends State<_MixerNameDialog> {
  final _name = TextEditingController();
  MixerNameTarget? _target;
  String? _error;
  bool _busy = true;
  bool _writing = false;
  bool _keptDraft = false;

  @override
  void initState() {
    super.initState();
    _read();
  }

  @override
  void dispose() {
    widget.store.closeMixerName();
    _name.dispose();
    super.dispose();
  }

  Future<void> _read([MixerNameTarget? previous]) async {
    if (previous != null) {
      if (_busy || !widget.store.mixerNameChanged(previous)) return;
      setState(() => _busy = true);
    }
    try {
      final target = await widget.store.readMixerName();
      if (!mounted) return;
      _target = target;
      _keptDraft = previous != null && _name.text != previous.name;
      if (_keptDraft) return;
      _name.value = TextEditingValue(
        text: target.name,
        selection: TextSelection(
          baseOffset: 0,
          extentOffset: target.name.length,
        ),
      );
    } on MixerNameException catch (e) {
      _error = e.message;
    } catch (_) {
      _error = 'Could not read the mixer name.';
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _rename(MixerNameTarget target) async {
    if (_busy || !widget.store.mixerNameIsCurrent(target)) return;
    setState(() => _busy = _writing = true);
    try {
      await widget.store.renameMixer(target, _name.text);
      if (mounted) Navigator.pop(context);
      return;
    } on MixerNameException catch (e) {
      _error = e.message;
    } catch (_) {
      _error = 'Rename unconfirmed. Check the mixer before retrying.';
    }
    if (mounted) setState(() => _busy = _writing = false);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final target = _target;
      final current =
          !_busy &&
          _error == null &&
          target != null &&
          widget.store.mixerNameIsCurrent(target);
      final conflict =
          !_busy &&
          _error == null &&
          target != null &&
          widget.store.mixerNameChanged(target);
      final changed = current && _name.text != target.name;
      final error = changed ? target.validate(_name.text) : null;
      return PopScope<void>(
        canPop: !_writing,
        child: ConsoleDialog(
          title: 'Rename mixer',
          content: SizedBox(
            width: 340,
            // As high as the field with its line below.
            height: MediaQuery.textScalerOf(context).scale(AppDesign.body) * 6,
            child: _busy
                ? const Center(child: ConsoleBusyBar(busy: true))
                : target == null || !current && !conflict
                ? Text(
                    _error ??
                        widget.store.mixerNameUnavailable ??
                        'Mixer or access changed. Reopen to check the name.',
                  )
                : TextField(
                    controller: _name,
                    readOnly: conflict,
                    autofocus: !conflict,
                    autocorrect: false,
                    enableSuggestions: false,
                    smartDashesType: SmartDashesType.disabled,
                    smartQuotesType: SmartQuotesType.disabled,
                    textInputAction: TextInputAction.done,
                    onChanged: (_) => setState(() {}),
                    decoration: InputDecoration(
                      labelText: conflict
                          ? (_name.text == target.name
                                ? 'Previous name'
                                : 'Your draft')
                          : 'Name on mixer',
                      helperText: conflict
                          ? 'Mixer renamed to “${widget.store.currentMixerName}”.'
                          : _keptDraft && changed
                          ? 'Current name “${target.name}”'
                          : null,
                      helperMaxLines: 2,
                      errorText: error,
                      errorMaxLines: 2,
                      counterText:
                          '${utf8.encode(_name.text).length}/${target.maxBytes} bytes',
                    ),
                  ),
          ),
          actions: [
            consoleDialogCancel(context, label: current || conflict ? 'Cancel' : 'Close', enabled: !_writing),
            if (conflict)
              ConsoleButton(
                label: 'Refresh',
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: () => _read(target),
              ),
            if (current)
              ConsoleButton(
                label: 'Rename',
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: changed && error == null
                    ? () => _rename(target)
                    : null,
              ),
          ],
        ),
      );
    },
  );
}
