/// Automatic asks every registered hardware driver to identify the host.
enum MixerType {
  automatic('Automatic', 'auto'),
  xair('Behringer X-Air', 'xair'),
  x32('Behringer X32', 'x32'),
  dl32s('Mackie DL32S', 'dl32s'),
  wing('Behringer WING', 'wing'),
  qu('Allen & Heath Qu', 'qu'),
  sq('Allen & Heath SQ, CQ, Qu-5/6/7', 'sq'),
  dlive('Allen & Heath dLive', 'dlive'),
  yamaha('Yamaha', 'yamaha'),
  studiolive('PreSonus StudioLive', 'studiolive'),
  soundcraftUi('Soundcraft Ui', 'soundcraft-ui'),
  server('OpenFader computer', 'openfader-server');

  const MixerType(this.label, this.driver);
  final String label;
  final String driver;

  static MixerType fromDriver(String driver) => values.firstWhere(
    (type) => type.driver == driver,
    orElse: () => automatic,
  );
}
