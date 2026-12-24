part of '../settings.dart';

/// The pages at the left of the open one.
class _Sidebar extends StatelessWidget {
  final List<Widget> rows;
  final Widget search;

  /// In place of the rows while searching.
  final Widget? results;
  const _Sidebar({required this.rows, required this.search, this.results});

  static const _width = AppDesign.touchTarget * 6;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    // Without the height to hold still, the search moves with the pages.
    final short = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    const gap = SizedBox(height: AppDesign.spaceXs);
    return Container(
      width: _width,
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      decoration: BoxDecoration(
        color: palette.headerBg,
        border: Border(right: BorderSide(color: palette.line)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!short || results != null) ...[search, gap],
          Expanded(
            child:
                results ??
                SingleChildScrollView(
                  padding: const EdgeInsets.only(bottom: AppDesign.spaceMd),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (short) ...[search, gap],
                      ConsoleSections(children: rows),
                    ],
                  ),
                ),
          ),
        ],
      ),
    );
  }
}
