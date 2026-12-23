import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

/// A bounded selector for native option sets, without assuming their size or
/// interpreting provider labels as channel or FX identifiers.
class CompactChoicePicker<T> extends StatefulWidget {
  final List<T> choices;
  final String Function(T) label;
  final bool Function(T) selected;
  final ValueChanged<T>? onSelected;

  /// A panel of its own, of a limited height. Otherwise the list belongs to
  /// the panel around it and takes the height that is left there.
  final bool framed;

  const CompactChoicePicker({
    super.key,
    required this.choices,
    required this.label,
    required this.selected,
    required this.onSelected,
    this.framed = true,
  });

  @override
  State<CompactChoicePicker<T>> createState() => _CompactChoicePickerState<T>();
}

class _CompactChoicePickerState<T> extends State<CompactChoicePicker<T>> {
  static const _framedHeight = 300.0;

  final _scroll = ScrollController();
  String _query = '';

  @override
  void initState() {
    super.initState();
    // The current choice is in sight from the start.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scroll.hasClients) return;
      final index = widget.choices.indexWhere(widget.selected);
      final row = ConsoleSectionRow.heightOf(context) + 1;
      _scroll.jumpTo(
        math.min(
          math.max(0, index - 1) * row,
          _scroll.position.maxScrollExtent,
        ),
      );
    });
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final choices = widget.choices
        .where((choice) => widget.label(choice).toLowerCase().contains(_query))
        .toList();
    // As tall as all choices also while searching, so nothing moves.
    final all =
        widget.choices.length * (ConsoleSectionRow.heightOf(context) + 1) - 1;
    final list = SizedBox(
      height: math.max(
        ConsoleSectionRow.heightOf(context),
        widget.framed ? math.min(_framedHeight, all) : all,
      ),
      child: choices.isEmpty
          ? const Center(child: Text('No matching options'))
          : ConsoleMoreBelow(
              surface: p.well,
              child: ListView.separated(
                controller: _scroll,
                primary: false,
                padding: EdgeInsets.zero,
                itemCount: choices.length,
                separatorBuilder: (_, _) =>
                    ColoredBox(color: p.line, child: const SizedBox(height: 1)),
                itemBuilder: (context, index) => _row(context, choices[index]),
              ),
            ),
    );
    final search = widget.choices.length > 8
        ? SizedBox(
            height: ConsoleSectionRow.heightOf(context),
            child: TextField(
              textAlignVertical: TextAlignVertical.center,
              decoration: const InputDecoration(
                hintText: 'Search options',
                prefixIcon: ConsoleSearchIcon(),
                isDense: true,
                filled: false,
                border: InputBorder.none,
                enabledBorder: InputBorder.none,
                focusedBorder: InputBorder.none,
              ),
              onChanged: (value) =>
                  setState(() => _query = value.trim().toLowerCase()),
            ),
          )
        : null;
    if (widget.framed) return ConsoleSections(children: [?search, list]);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (search != null) ...[
          search,
          ColoredBox(color: p.line, child: const SizedBox(height: 1)),
        ],
        Flexible(child: list),
      ],
    );
  }

  Widget _row(BuildContext context, T choice) {
    final p = ConsolePalette.of(context);
    final label = widget.label(choice);
    final selected = widget.selected(choice);
    final select = widget.onSelected;
    return Semantics(
      button: true,
      selected: selected,
      enabled: select != null,
      label: label,
      excludeSemantics: true,
      onTap: select == null ? null : () => select(choice),
      child: Tooltip(
        message: label,
        child: InkWell(
          onTap: select == null ? null : () => select(choice),
          child: Ink(
            color: selected ? p.accentFill : null,
            height: ConsoleSectionRow.heightOf(context),
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: AppDesign.type(
                      AppDesign.controlLabel,
                      color: selected
                          ? p.onAccent
                          : select == null
                          ? p.disabledText
                          : p.text,
                      weight: FontWeight.w500,
                    ),
                  ),
                ),
                if (selected)
                  Icon(
                    Icons.check,
                    size: AppDesign.iconSize,
                    color: p.onAccent,
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Immediate selection with live invalidation when the target changes.
Future<T?> showCompactChoiceDialog<T>({
  required BuildContext context,
  required String title,
  required List<T> choices,
  required String Function(T) label,
  required bool Function(T) selected,
  required Listenable changes,
  required bool Function() isCurrent,
}) => showConsoleDialog<T>(
  context,
  builder: (dialogContext) => ListenableBuilder(
    listenable: changes,
    builder: (context, _) {
      final current = isCurrent();
      return ConsolePanelDialog(
        title: title,
        sections: [
          Flexible(
            child: CompactChoicePicker<T>(
              framed: false,
              choices: choices,
              label: label,
              selected: selected,
              onSelected: current
                  ? (choice) {
                      if (isCurrent()) Navigator.pop(dialogContext, choice);
                    }
                  : null,
            ),
          ),
          if (!current)
            const Padding(
              padding: AppDesign.panelPadding,
              child: Text(
                'The setting or connection changed. Reopen this control.',
              ),
            ),
        ],
      );
    },
  ),
);
