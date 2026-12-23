part of 'scene_file_editor.dart';

class _SceneComparison extends StatefulWidget {
  final String source;
  final SceneFileComparison result;
  final Map<String, String> strips;

  const _SceneComparison({
    required this.source,
    required this.result,
    required this.strips,
  });

  @override
  State<_SceneComparison> createState() => _SceneComparisonState();
}

class _SceneComparisonState extends State<_SceneComparison> {
  final _search = TextEditingController();
  bool _skipped = false;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  String _title(String key, String label) {
    final strip = widget.strips[key] ?? key.replaceAll('/', ' ').toUpperCase();
    return '$strip · $label';
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final result = widget.result;
    final query = _search.text.trim().toLowerCase();
    final rows = <({String title, String detail})>[];
    void add(String key, String label, String detail) {
      final title = _title(key, label);
      if (query.isEmpty ||
          '$key $title $detail'.toLowerCase().contains(query)) {
        rows.add((title: title, detail: detail));
      }
    }

    if (_skipped) {
      for (final item in result.skipped) {
        add(item.key, item.label, switch (item.reason) {
          SceneSkip.fileOnly => 'Scene only',
          SceneSkip.mixerOnly => 'Mixer only',
          SceneSkip.incompatible => 'Different control definition',
        });
      }
    } else {
      for (final item in result.differences) {
        final field = item.field;
        String display(Object? value) =>
            value is String ? '“$value”' : _value(field, value);
        final scene = display(field['value']);
        final mixer = display(item.mixer);
        add(
          field['key'] as String,
          field['label'] as String,
          'Scene  $scene    ·    Mixer  $mixer',
        );
      }
    }
    final count = result.differences.length;
    final summary = count == 1 ? '1 difference' : '$count differences';
    return Scaffold(
      backgroundColor: p.background,
      appBar: AppBar(
        foregroundColor: p.text,
        backgroundColor: p.panel,
        titleSpacing: AppDesign.spaceXs,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ConsoleShrink(child: Text(
              '$summary · ${result.compared} compared',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: AppDesign.type(
                AppDesign.sectionTitle,
                weight: FontWeight.w600,
              ),
            )),
            ConsoleShrink(child: Text(
              '${widget.source} · File units',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: AppDesign.type(AppDesign.caption, color: p.mutedText),
            )),
          ],
        ),
      ),
      body: SafeArea(
        top: false,
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(
              maxWidth: AppDesign.settingsSidebarBreakpoint,
            ),
            child: CustomScrollView(
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              slivers: [
                SliverToBoxAdapter(child: _filters(result, p)),
                if (rows.isEmpty)
                  SliverFillRemaining(
                    hasScrollBody: false,
                    child: Center(
                      child: Text(
                        query.isNotEmpty
                            ? 'No matches'
                            : result.compared == 0
                            ? 'No comparable controls'
                            : 'Compared file values match',
                        style: AppDesign.type(AppDesign.body, color: p.mutedText),
                      ),
                    ),
                  )
                else
                  SliverList.builder(
                    itemCount: rows.length,
                    itemBuilder: (_, index) {
                      final row = rows[index];
                      return ListTile(
                        title: Text(
                          row.title,
                          style: AppDesign.type(
                            AppDesign.controlLabel,
                            color: p.text,
                          ),
                        ),
                        subtitle: Text(
                          row.detail,
                          style: AppDesign.type(
                            AppDesign.body,
                            color: _skipped ? p.mutedText : p.accent,
                          ),
                        ),
                      );
                    },
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _filters(SceneFileComparison result, ConsolePalette p) => Padding(
    padding: AppDesign.panelPadding,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (result.differences.isNotEmpty || result.skipped.isNotEmpty)
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _search,
                  onChanged: (_) => setState(() {}),
                  textInputAction: TextInputAction.search,
                  decoration: InputDecoration(
                    isDense: true,
                    hintText: _skipped ? 'Search skipped' : 'Search',
                    prefixIcon: const ConsoleSearchIcon(),
                    suffixIcon: _search.text.isEmpty
                        ? null
                        : ConsoleIconButton(
                            onPressed: () => setState(_search.clear),
                            label: 'Clear search',
                            child: const Icon(Icons.clear),
                          ),
                  ),
                ),
              ),
              if (result.skipped.isNotEmpty) ...[
                const SizedBox(width: AppDesign.spaceSm),
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: MediaQuery.sizeOf(context).width * .42,
                  ),
                  child: ConsoleButton(
                    selected: _skipped,
                    label: 'Skipped · ${result.skipped.length}',
                    onPressed: () => setState(() {
                      _skipped = !_skipped;
                      _search.clear();
                    }),
                  ),
                ),
              ],
            ],
          ),
        if (result.filePreserved > 0 || result.mixerPreserved > 0)
          Padding(
            padding: const EdgeInsets.only(top: AppDesign.spaceSm),
            child: Text(
              'Preserved · Scene ${result.filePreserved} · Mixer ${result.mixerPreserved}',
              style: AppDesign.type(AppDesign.smallLabel, color: p.mutedText),
            ),
          ),
      ],
    ),
  );
}
