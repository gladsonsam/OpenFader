import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../layout/console_sections.dart';
import '../text/console_text.dart';

/// A field behind its name in a panel, in line with a [ConsoleSelectRow].
class ConsoleFieldRow extends StatelessWidget {
  final String label;
  final String hint;
  final TextEditingController controller;
  final TextInputType? keyboardType;
  final bool enabled;

  /// For a password.
  final bool obscure;
  final int? maxLength;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;

  /// A key behind it.
  final Widget? end;
  const ConsoleFieldRow({
    super.key,
    required this.label,
    this.hint = '',
    required this.controller,
    this.keyboardType,
    this.enabled = true,
    this.obscure = false,
    this.maxLength,
    this.onChanged,
    this.onSubmitted,
    this.end,
  });

  @override
  Widget build(BuildContext context) => ConsoleSectionRow(
    children: [
      Container(
        width: AppDesign.touchTarget * 2,
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        alignment: Alignment.centerLeft,
        child: ExcludeSemantics(
          child: ConsoleText(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
      Expanded(
        child: Center(
          child: Semantics(
            label: label,
            child: TextField(
              controller: controller,
              keyboardType: keyboardType,
              enabled: enabled,
              obscureText: obscure,
              maxLength: maxLength,
              autocorrect: false,
              enableSuggestions: !obscure,
              textAlignVertical: TextAlignVertical.center,
              style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
              decoration: InputDecoration(
                hintText: hint,
                counterText: '',
                isDense: true,
                filled: false,
                border: InputBorder.none,
                enabledBorder: InputBorder.none,
                focusedBorder: InputBorder.none,
                disabledBorder: InputBorder.none,
              ),
              onChanged: onChanged,
              onSubmitted: onSubmitted,
            ),
          ),
        ),
      ),
      ?end,
    ],
  );
}
