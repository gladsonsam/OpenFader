import '../ui/console.dart';

import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import 'compact_choice_picker.dart';

class DestinationControlEditor extends StatefulWidget {
  final Listenable changes;
  final int Function() accessEpoch;
  final bool Function(DestinationControlVm) isCurrent;
  final Future<String?> Function(DestinationControlVm, double) apply;
  final DestinationControlVm control;
  final bool quickChoice;
  const DestinationControlEditor({
    super.key,
    this.quickChoice = false,
    required this.changes,
    required this.accessEpoch,
    required this.isCurrent,
    required this.apply,
    required this.control,
  });
  @override
  State<DestinationControlEditor> createState() =>
      _DestinationControlEditorState();
}

class _DestinationControlEditorState extends State<DestinationControlEditor> {
  late double _selected = widget.control.value!;
  late final int _accessEpoch;
  bool get _current =>
      !widget.control.readOnly &&
      widget.accessEpoch() == _accessEpoch &&
      widget.isCurrent(widget.control);
  bool _sending = false;
  String? _error;
  TextEditingController? _number;

  @override
  void initState() {
    super.initState();
    _accessEpoch = widget.accessEpoch();
    if (widget.control.numeric) {
      final value = widget.control.value!;
      _number = TextEditingController(
        text: value.toStringAsFixed(widget.control.decimals),
      );
    }
  }

  @override
  void dispose() {
    _number?.dispose();
    super.dispose();
  }

  Future<void> _apply() async {
    if (_sending || !_current || !widget.control.allowsValue(_selected)) return;
    setState(() {
      _sending = true;
      _error = null;
    });
    final error = await widget.apply(widget.control, _selected);
    if (!mounted) return;
    if (error == null) {
      Navigator.of(context).pop();
    } else {
      setState(() {
        _sending = false;
        if (widget.quickChoice) _selected = widget.control.value!;
        _error = error;
      });
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.changes,
    builder: (context, _) {
      final control = widget.control;
      final current = _current;
      final quick =
          widget.quickChoice &&
          !control.pairedTapChoices &&
          !control.numeric &&
          control.choices.isNotEmpty &&
          control.authority == 'verified';
      void choose(DestinationChoiceVm choice) {
        if (!_current || _sending) return;
        if (quick && choice.value == control.value) {
          Navigator.of(context).pop();
          return;
        }
        setState(() => _selected = choice.value);
        if (quick) _apply();
      }

      final select = current && !_sending ? choose : null;
      final palette = ConsolePalette.of(context);
      final cancel = ConsoleButton(
        label: 'Cancel',
        size: ConsoleButtonSize.regular,
        onPressed: _sending ? null : () => Navigator.pop(context),
      );
      return PopScope(
        canPop: !_sending,
        child: ConsoleDialog(
          title: '${control.label}, ${control.destinationName}',
          content: SizedBox(
            width: 420,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (!quick && !control.pairedTapChoices)
                  Text(control.description),
                if (control.authority == 'accepted') ...[
                  const SizedBox(height: 8),
                  const Text(
                    'The displayed value is accepted but not independently confirmed.',
                  ),
                ],
                if (!quick && !control.pairedTapChoices)
                  const SizedBox(height: 8),
                if (control.numeric)
                  TextField(
                    controller: _number,
                    enabled: current && !_sending,
                    keyboardType: TextInputType.numberWithOptions(
                      decimal: true,
                      signed: control.min! < 0,
                    ),
                    decoration: InputDecoration(
                      labelText: control.label,
                      suffixText: control.unit,
                      helperText:
                          '${control.min!.toStringAsFixed(control.decimals)}–${control.max!.toStringAsFixed(control.decimals)}${control.unit.isEmpty ? '' : ' ${control.unit}'}',
                      errorText: control.allowsValue(_selected)
                          ? null
                          : 'Enter a value within this range.',
                    ),
                    onChanged: (text) => setState(() {
                      _selected = double.tryParse(text) ?? double.nan;
                    }),
                  ),
                if (control.pairedTapChoices)
                  _TapChoices(
                    choices: control.choices,
                    value: _selected,
                    onSelected: select,
                  )
                else if (control.pairedSourceChoices)
                  _PairedSources(
                    choices: control.choices,
                    value: _selected,
                    onSelected: select,
                  )
                else if (control.choices.isNotEmpty)
                  CompactChoicePicker<DestinationChoiceVm>(
                    choices: control.choices,
                    label: (choice) => choice.label,
                    selected: (choice) => choice.value == _selected,
                    onSelected: select,
                  ),
                if (quick && _sending) const LinearProgressIndicator(),
                if (!current && !_sending && _error == null) ...[
                  const SizedBox(height: 8),
                  const Text('Setting changed. Reopen to edit.'),
                ],
                if (_error != null) ...[
                  const SizedBox(height: 8),
                  Text(_error!, style: TextStyle(color: palette.meterAmber)),
                ],
              ],
            ),
          ),
          actions: quick
              ? [cancel]
              : consoleDialogActions(
                  context,
                  canCancel: !_sending,
                  confirmLabel: _sending
                      ? 'Sending…'
                      : control.pairedTapChoices
                      ? 'Apply'
                      : 'Apply to ${control.targetLabel}',
                  onConfirm:
                      current &&
                          !_sending &&
                          control.allowsValue(_selected) &&
                          _selected != control.value
                      ? _apply
                      : null,
                ),
        ),
      );
    },
  );
}

/// Each pair is one tap without and with mute. The last tap may be a
/// standalone choice. Resolve only provider-supplied values on Apply.
class _TapChoices extends StatelessWidget {
  const _TapChoices({
    required this.choices,
    required this.value,
    required this.onSelected,
  });
  final List<DestinationChoiceVm> choices;
  final double value;
  final ValueChanged<DestinationChoiceVm>? onSelected;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final selected = choices.indexWhere((c) => c.value == value);
    if (selected < 0) return const Text('Tap unavailable');
    final base = selected - selected % 2;
    final withMute = selected.isOdd;
    final select = onSelected;
    Widget tap(int index) {
      final active = index == base;
      final variant = withMute && index + 1 < choices.length ? index + 1 : index;
      return Semantics(
        selected: active,
        child: TextButton(
          style: TextButton.styleFrom(
            alignment: Alignment.centerLeft,
            foregroundColor: active ? palette.accent : palette.text,
            backgroundColor: active
                ? palette.processingSelected
                : palette.panel.withValues(alpha: 0),
            minimumSize: const Size(44, 44),
          ),
          onPressed: select == null ? null : () => select(choices[variant]),
          child: Row(children: [
            Expanded(child: Text(choices[index].label)),
            if (active) const Icon(Icons.check, size: 18),
          ]),
        ),
      );
    }

    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (var i = 0; i < choices.length; i += 2) tap(i),
      if (base + 1 < choices.length)
        SwitchListTile(
          contentPadding: const EdgeInsets.only(left: 12),
          title: const Text('Include mute'),
          value: withMute,
          onChanged: select == null
              ? null
              : (enabled) => select(choices[enabled ? base + 1 : base]),
        ),
    ]);
  }
}

class _PairedSources extends StatelessWidget {
  const _PairedSources(
      {required this.choices, required this.value, required this.onSelected});
  final List<DestinationChoiceVm> choices;
  final double value;
  final ValueChanged<DestinationChoiceVm>? onSelected;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    Widget option(DestinationChoiceVm choice) {
      final selected = choice.value == value;
      final action = onSelected == null ? null : () => onSelected!(choice);
      return Semantics(
          button: true,
          enabled: action != null,
          selected: selected,
          excludeSemantics: true,
          label: choice.label,
          onTap: action,
          child: TextButton(
              onPressed: action,
              style: TextButton.styleFrom(
                  minimumSize: const Size(44, 48),
                  padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 8),
                  backgroundColor:
                      selected ? palette.processingSelected : palette.chip,
                  foregroundColor: selected ? palette.accent : palette.text),
              child: Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                if (selected) ...[
                  const Icon(Icons.check, size: 16),
                  const SizedBox(width: 4),
                ],
                Flexible(
                    child: Text(choice.label, textAlign: TextAlign.center)),
              ])));
    }

    return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          option(choices.first),
          for (var i = 1; i < choices.length; i += 2) ...[
            const SizedBox(height: 6),
            Row(children: [
              Expanded(child: option(choices[i])),
              const SizedBox(width: 6),
              Expanded(child: option(choices[i + 1])),
            ]),
          ],
        ]);
  }
}
