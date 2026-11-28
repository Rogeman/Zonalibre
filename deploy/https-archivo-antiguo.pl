#!/usr/bin/perl
# Cambia http:// por https:// en los enlaces a zonalibre del archivo antiguo (Movable Type).
#
#   perl https-archivo-antiguo.pl [--aplicar] [--muestras DIR] CARPETA
#
# - Solo http://zonalibre.org y http://<una-etiqueta>.zonalibre.org (lo que cubre el certificado
#   *.zonalibre.org). Los enlaces a otras webs no se tocan: muchas no tienen https.
# - Trabaja byte a byte (sin decodificar): no estropea ficheros en latin1.
# - Solo reescribe los ficheros que cambian; conserva permisos, dueño y fecha de modificación.
# - Sin --aplicar solo cuenta (y con --muestras guarda el antes/después de algunos ficheros).
use strict;
use warnings;
use File::Find;
use File::Copy qw(copy);

my $aplicar = 0;
my $muestras;
while (@ARGV && $ARGV[0] =~ /^--/) {
    my $o = shift @ARGV;
    if ($o eq '--aplicar') { $aplicar = 1 }
    elsif ($o eq '--muestras') { $muestras = shift @ARGV }
    else { die "opción desconocida: $o\n" }
}
my $raiz = shift @ARGV or die "uso: $0 [--aplicar] [--muestras DIR] CARPETA\n";

my $ext = qr/\.(?:html?|shtml|css|js|xml|rdf|php)$/i;
# http://zonalibre.org o http://algo.zonalibre.org, seguido de algo que no continúe el nombre
my $re = qr{http://((?:[a-z0-9_-]+\.)?zonalibre\.org)(?=[/:"'\s<>)?#\\]|$)}i;

my ($vistos, $cambiados, $reemplazos, $errores, $n_muestras) = (0, 0, 0, 0, 0);
find({ no_chdir => 1, wanted => sub {
    my $f = $File::Find::name;
    return unless -f $f && !-l $f && $f =~ $ext;
    $vistos++;
    open(my $in, '<:raw', $f) or do { $errores++; warn "no se puede leer $f: $!\n"; return };
    local $/;
    my $txt = <$in>;
    close $in;
    my $n = ($txt =~ s/$re/https:\/\/$1/g);
    return unless $n;
    $cambiados++;
    $reemplazos += $n;
    if ($muestras && $n_muestras < 20 && rand() < 0.002) {
        $n_muestras++;
        (my $nombre = $f) =~ s{[/ ]}{_}g;
        copy($f, "$muestras/$nombre.antes");
        open(my $o, '>:raw', "$muestras/$nombre.despues"); print $o $txt; close $o;
    }
    return unless $aplicar;
    my @st = stat($f);
    my $tmp = "$f.zl-https-tmp";
    open(my $out, '>:raw', $tmp) or do { $errores++; warn "no se puede escribir $tmp: $!\n"; return };
    print $out $txt;
    close $out or do { $errores++; unlink $tmp; warn "error cerrando $tmp\n"; return };
    chmod($st[2] & 07777, $tmp);
    chown($st[4], $st[5], $tmp);
    utime($st[8], $st[9], $tmp);
    rename($tmp, $f) or do { $errores++; unlink $tmp; warn "no se puede renombrar $tmp: $!\n" };
    print STDERR "  $cambiados ficheros cambiados...\n" if $cambiados % 20000 == 0;
}}, $raiz);

printf "%s: %d ficheros revisados, %d con enlaces http a zonalibre, %d enlaces cambiados, %d errores\n",
    ($aplicar ? 'APLICADO' : 'PRUEBA (sin cambios)'), $vistos, $cambiados, $reemplazos, $errores;
exit($errores ? 1 : 0);
