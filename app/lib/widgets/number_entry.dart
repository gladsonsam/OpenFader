import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

/// Show a numeric entry dialog for [title]. Returns the accepted value or
/// null when cancelled. [initial] is the live value text. Values outside
/// [min]/[max] are rejected, never clamped into a different command.
Future<double?> showNumberEntry({
  required BuildContext context,
  required String title,
  required String initial,
  required double min,
  required double max,
  String? rangeText,
}) => showConsoleDialog<double>(
  context,
  builder: (_) => _NumberEntry(
    title: title,
    initial: initial,
    min: min,
    max: max,
    range: rangeText ?? '${min.toStringAsFixed(1)} … ${max.toStringAsFixed(1)}',
  ),
);

class _NumberEntry extends StatefulWidget {
  final String title, initial, range;
  final double min, max;

  const _NumberEntry({
    required this.title,
    required this.initial,
    required this.min,
    required this.max,
    required this.range,
  });

  @override
  State<_NumberEntry> createState() => _NumberEntryState();
}

class _NumberEntryState extends State<_NumberEntry> {
  late final _controller = TextEditingController(text: widget.initial)
    ..selection = TextSelection(
      baseOffset: 0,
      extentOffset: widget.initial.length,
    );
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    if (ModalRoute.of(context)?.isCurrent != true) return;
    // Parse the whole paste. Stripping characters can turn a cut into a boost.
    final raw = _controller.text
        .trim()
        .toLowerCase()
        .replaceAll(',', '.')
        .replaceAll('−', '-');
    final value = double.tryParse(raw);
    if (value == null || !value.isFinite) {
      setState(() => _error = 'Enter a number.');
    } else if (!widget.min.isFinite ||
        !widget.max.isFinite ||
        value < widget.min ||
        value > widget.max) {
      setState(() => _error = 'Outside ${widget.range}');
    } else {
      Navigator.pop(context, value);
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    OutlineInputBorder outline(Color color) => OutlineInputBorder(
      borderRadius: BorderRadius.circular(8),
      borderSide: BorderSide(color: color),
    );
    return ConsoleDialog(
      title: widget.title,
      content: SizedBox(
        width: 280,
        child: Semantics(
          label: widget.title,
          child: TextField(
            controller: _controller,
            autofocus: true,
            keyboardType: const TextInputType.numberWithOptions(
              signed: true,
              decimal: true,
            ),
            textInputAction: TextInputAction.done,
            style: consoleTextStyle(
              context,
              ConsoleTextRole.entryValue,
              tone: ConsoleTextTone.accent,
            ),
            decoration: InputDecoration(
              filled: true,
              fillColor: palette.well,
              helperText: 'Range ${widget.range}',
              helperStyle: consoleTextStyle(
                context,
                ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
              errorText: _error,
              errorStyle: consoleTextStyle(
                context,
                ConsoleTextRole.smallLabel,
                tone: ConsoleTextTone.danger,
              ),
              border: outline(palette.line),
              enabledBorder: outline(palette.line),
              focusedBorder: outline(palette.accent),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 12,
                vertical: 12,
              ),
            ),
            onChanged: (_) {
              if (_error != null) setState(() => _error = null);
            },
            onSubmitted: (_) => _submit(),
          ),
        ),
      ),
      actions: [
        ConsoleButton(
          label: 'Cancel',
          variant: ConsoleButtonVariant.quiet,
          size: ConsoleButtonSize.regular,
          onPressed: () => Navigator.pop(context),
        ),
        ConsoleButton(
          label: 'Set',
          variant: ConsoleButtonVariant.primary,
          size: ConsoleButtonSize.regular,
          onPressed: _submit,
        ),
      ],
    );
  }
}
