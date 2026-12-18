//! Testes do rasterizador/decodificador de comandos da GPU com VRAM sintetica.
//! Cada teste monta pacotes GP0/GP1 a mao e confere pixels na VRAM.
//! Salve como `src/gpu_tests.rs`; o `gpu.rs` ja declara `mod tests;` via #[path].

use super::*;

fn gp0(g: &mut Gpu, words: &[u32]) {
    for &w in words {
        g.write_gp0(w);
    }
}

fn px(g: &Gpu, x: u32, y: u32) -> u16 {
    g.vram[Gpu::idx(x, y)]
}

fn set(g: &mut Gpu, x: u32, y: u32, v: u16) {
    let i = Gpu::idx(x, y);
    g.vram[i] = v;
}

fn xy(x: i32, y: i32) -> u32 {
    (((y as u32) & 0x7FF) << 16) | ((x as u32) & 0x7FF)
}

/// CLUT em (0,500): entrada 0 = 0x0000 (transparente), 1 = 0x7FFF, 2 = 0x001F.
/// Pagina de textura 4bpp em (0,0) com a linha de texels 0,1,2,0 (4 texels = 1 word).
/// Devolve a palavra "clut" (bits 16..31 da word uv+clut).
fn setup_4bpp(g: &mut Gpu) -> u32 {
    set(g, 0, 500, 0x0000);
    set(g, 1, 500, 0x7FFF);
    set(g, 2, 500, 0x001F);
    set(g, 0, 0, 0x0210); // texels: idx0=0, idx1=1, idx2=2, idx3=0
    gp0(g, &[0xE100_0000]); // tpage x=0,y=0, 4bpp
    (500 << 6) | 0 // clut_x = 0, clut_y = 500
}

#[test]
fn gpu_texel_zero_e_transparente() {
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g);
    for x in 100..104 {
        set(&mut g, x, 100, 0x1234);
    }
    // 0x65 = sprite texturizado, tamanho variavel, textura crua
    gp0(&mut g, &[0x6500_0000, xy(100, 100), (clut << 16), 4 | (1 << 16)]);
    assert_eq!(px(&g, 100, 100), 0x1234, "texel 0 deveria ser transparente");
    assert_eq!(px(&g, 101, 100), 0x7FFF);
    assert_eq!(px(&g, 102, 100), 0x001F);
    assert_eq!(px(&g, 103, 100), 0x1234, "texel 0 deveria ser transparente");
}

#[test]
fn gpu_texel_zero_em_8bpp_e_16bpp() {
    let mut g = Gpu::new();
    // 8bpp: CLUT em (0,500) -> entrada 0 = 0, entrada 5 = 0x03E0
    set(&mut g, 0, 500, 0x0000);
    set(&mut g, 5, 500, 0x03E0);
    set(&mut g, 0, 0, 0x0500); // texel0 = 0x00, texel1 = 0x05
    gp0(&mut g, &[0xE100_0080]); // depth = 1 (8bpp)
    set(&mut g, 50, 50, 0xAAAA);
    set(&mut g, 51, 50, 0xAAAA);
    gp0(&mut g, &[0x6500_0000, xy(50, 50), ((500 << 6) << 16), 2 | (1 << 16)]);
    assert_eq!(px(&g, 50, 50), 0xAAAA);
    assert_eq!(px(&g, 51, 50), 0x03E0);
    // 16bpp: texel 0x0000 transparente, 0x8000 (preto opaco) desenha
    let mut g = Gpu::new();
    set(&mut g, 0, 0, 0x0000);
    set(&mut g, 1, 0, 0x8000);
    gp0(&mut g, &[0xE100_0100]); // depth = 2 (16bpp)
    set(&mut g, 10, 10, 0x1111);
    set(&mut g, 11, 10, 0x1111);
    gp0(&mut g, &[0x6500_0000, xy(10, 10), 0, 2 | (1 << 16)]);
    assert_eq!(px(&g, 10, 10), 0x1111);
    assert_eq!(px(&g, 11, 10), 0x8000);
}

#[test]
fn gpu_sprites_de_tamanho_fixo_nao_dessincronizam() {
    // Comprimentos dos pacotes: sem word wh nos tamanhos fixos.
    assert_eq!(gp0_length(0x60, 0), 3); // variavel, liso
    assert_eq!(gp0_length(0x64, 0), 4); // variavel, texturizado
    assert_eq!(gp0_length(0x68, 0), 2); // 1x1 liso
    assert_eq!(gp0_length(0x6C, 0), 3); // 1x1 texturizado
    assert_eq!(gp0_length(0x70, 0), 2); // 8x8 liso
    assert_eq!(gp0_length(0x74, 0), 3); // 8x8 texturizado
    assert_eq!(gp0_length(0x78, 0), 2); // 16x16 liso
    assert_eq!(gp0_length(0x7C, 0), 3); // 16x16 texturizado

    // Um 0x7C seguido de um fill: o fill precisa executar (antes o 0x7C "comia" 1 word).
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g);
    gp0(&mut g, &[0x7D00_0000, xy(200, 200), (clut << 16)]);
    gp0(&mut g, &[0x0200_00FF, xy(0, 300), 16 | (1 << 16)]); // fill vermelho 16x1
    assert!(g.gp0.is_empty(), "pacote ficou pela metade (desync)");
    assert_eq!(px(&g, 0, 300), 0x001F, "o fill depois do sprite nao executou");
}

#[test]
fn gpu_sprite_fixo_desenha_o_tamanho_certo() {
    let mut g = Gpu::new();
    // 0x78 = 16x16 liso, cor 0x0000FF (vermelho = bits 0-7)
    gp0(&mut g, &[0x7800_00FF, xy(100, 100)]);
    assert_eq!(px(&g, 100, 100), 0x001F);
    assert_eq!(px(&g, 115, 115), 0x001F);
    assert_eq!(px(&g, 116, 100), 0);
    assert_eq!(px(&g, 100, 116), 0);
    // 0x70 = 8x8 ; 0x68 = 1x1
    gp0(&mut g, &[0x7000_FF00, xy(300, 100)]); // verde
    assert_eq!(px(&g, 307, 107), 0x03E0);
    assert_eq!(px(&g, 308, 100), 0);
    gp0(&mut g, &[0x6800_0000 | 0xFF0000, xy(400, 100)]); // azul
    assert_eq!(px(&g, 400, 100), 0x7C00);
    assert_eq!(px(&g, 401, 100), 0);
}

#[test]
fn gpu_cor_24_para_15_bits_em_fill_e_retangulo() {
    let mut g = Gpu::new();
    gp0(&mut g, &[0x0200_00FF, xy(0, 0), 16 | (1 << 16)]);   // R
    gp0(&mut g, &[0x0200_FF00, xy(0, 1), 16 | (1 << 16)]);   // G
    gp0(&mut g, &[0x02FF_0000, xy(0, 2), 16 | (1 << 16)]);   // B (word0 = 0x02|BBGGRR -> 0xFF0000)
    assert_eq!(px(&g, 0, 0), 0x001F);
    assert_eq!(px(&g, 0, 1), 0x03E0);
    // O comando fica nos 8 bits altos; B = bits 16-23
    let mut g = Gpu::new();
    gp0(&mut g, &[0x0200_0000 | 0x00FF_0000, xy(0, 0), 16 | (1 << 16)]);
    assert_eq!(px(&g, 0, 0), 0x7C00);
    // fill alinha largura a multiplos de 16
    let mut g = Gpu::new();
    gp0(&mut g, &[0x0200_00FF, xy(0, 0), 17 | (1 << 16)]);
    assert_eq!(px(&g, 31, 0), 0x001F);
    assert_eq!(px(&g, 32, 0), 0);
    // retangulo liso variavel (0x60)
    let mut g = Gpu::new();
    gp0(&mut g, &[0x6000_80FF, xy(10, 10), 2 | (1 << 16)]);
    assert_eq!(px(&g, 10, 10), 0x001F | (16 << 5)); // R=255>>3, G=0x80>>3
}

#[test]
fn gpu_gp1_08_largura_e_altura() {
    let mut g = Gpu::new();
    g.write_gp1(0x0800_0003); // 640 x 240
    assert_eq!((g.display.2, g.display.3), (640, 240));
    g.write_gp1(0x0800_0027); // 640 x 480 entrelacado
    assert_eq!((g.display.2, g.display.3), (640, 480));
    g.write_gp1(0x0800_0001); // 320 x 240
    assert_eq!((g.display.2, g.display.3), (320, 240));
    g.write_gp1(0x0800_0000); // 256 x 240
    assert_eq!((g.display.2, g.display.3), (256, 240));
    g.write_gp1(0x0800_0002); // 512 x 240
    assert_eq!(g.display.2, 512);
    g.write_gp1(0x0800_0040); // 368 x 240
    assert_eq!(g.display.2, 368);
    g.write_gp1(0x0500_0000 | (256 << 10) | 8); // inicio da area exibida: x=8, y=256
    assert_eq!((g.display.0, g.display.1), (8, 256));
}

#[test]
fn gpu_coordenadas_negativas_do_sprite() {
    let mut g = Gpu::new();
    // 16x16 liso em x=-8: so as colunas 0..7 aparecem; nada pode vazar para x=1016..1023.
    gp0(&mut g, &[0x7800_00FF, xy(-8, 20)]);
    assert_eq!(px(&g, 0, 20), 0x001F);
    assert_eq!(px(&g, 7, 20), 0x001F);
    assert_eq!(px(&g, 8, 20), 0);
    assert_eq!(px(&g, 1016, 20), 0, "sprite com x<0 vazou para o lado direito da VRAM");
    // y negativo tambem
    let mut g = Gpu::new();
    gp0(&mut g, &[0x7800_00FF, xy(30, -8)]);
    assert_eq!(px(&g, 30, 0), 0x001F);
    assert_eq!(px(&g, 30, 7), 0x001F);
    assert_eq!(px(&g, 30, 8), 0);
    assert_eq!(px(&g, 30, 504), 0, "sprite com y<0 vazou para o fim da VRAM");
}

#[test]
fn gpu_modulacao_da_textura_pela_cor() {
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g);
    // 0x64 = modulado; cor 0x80 = neutro; 0x40 = metade (fade)
    gp0(&mut g, &[0x6480_8080, xy(10, 10), clut << 16, 4 | (1 << 16)]);
    assert_eq!(px(&g, 11, 10), 0x7FFF, "cor 0x80 e neutra");
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g);
    gp0(&mut g, &[0x6440_4040, xy(10, 10), clut << 16, 4 | (1 << 16)]);
    assert_eq!(px(&g, 11, 10), 15 | (15 << 5) | (15 << 10), "metade do brilho");
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g);
    gp0(&mut g, &[0x6540_4040, xy(10, 10), clut << 16, 4 | (1 << 16)]); // 0x65 = crua
    assert_eq!(px(&g, 11, 10), 0x7FFF, "textura crua ignora a cor");
}

#[test]
fn gpu_semitransparencia() {
    // R=10 no destino, G=5. Fonte: R=10 (0x50>>3). Modo 1 (aditivo): R=20, G=5.
    let dst = 10 | (5 << 5);
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE100_0020]); // abr = 1
    set(&mut g, 10, 10, dst);
    gp0(&mut g, &[0x6200_0050, xy(10, 10), 1 | (1 << 16)]); // 0x62 = liso semitransparente
    assert_eq!(px(&g, 10, 10), 20 | (5 << 5));
    // Modo 0 (media): R=(10+10)/2=10, G=(5+0)/2=2
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE100_0000]);
    set(&mut g, 10, 10, dst);
    gp0(&mut g, &[0x6200_0050, xy(10, 10), 1 | (1 << 16)]);
    assert_eq!(px(&g, 10, 10), 10 | (2 << 5));
    // Modo 2 (subtrativo) satura em 0
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE100_0040]);
    set(&mut g, 10, 10, dst);
    gp0(&mut g, &[0x6200_0050, xy(10, 10), 1 | (1 << 16)]);
    assert_eq!(px(&g, 10, 10), 0 | (5 << 5));
    // Liso opaco (0x60) nao mistura
    let mut g = Gpu::new();
    set(&mut g, 10, 10, dst);
    gp0(&mut g, &[0x6000_0050, xy(10, 10), 1 | (1 << 16)]);
    assert_eq!(px(&g, 10, 10), 10);
    // Texturizado: so texel com bit 15 mistura; sem o bit, escreve opaco.
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE100_0120]); // 16bpp + abr=1
    set(&mut g, 0, 0, 0x8000 | 10);       // semitransparente: R=10 (+dst)
    set(&mut g, 1, 0, 10);                // opaco
    set(&mut g, 10, 10, dst);
    set(&mut g, 11, 10, dst);
    gp0(&mut g, &[0x6700_0000, xy(10, 10), 0, 2 | (1 << 16)]); // 0x67 = tex crua semi
    assert_eq!(px(&g, 10, 10) & 0x7FFF, 20 | (5 << 5), "bit15=1 mistura");
    assert_eq!(px(&g, 11, 10), 10, "bit15=0 escreve opaco");
}

// ---------------------------------------------------------------- poligonos e linhas

fn count_set(g: &Gpu, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if px(g, x, y) != 0 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn gpu_poligono_triangulo_liso_regra_top_left() {
    let mut g = Gpu::new();
    // triangulo reto de cateto 10: (0,0),(10,0),(0,10) -> pixels com x+y <= 9 = 55
    gp0(&mut g, &[0x2000_00FF, xy(0, 0), xy(10, 0), xy(0, 10)]);
    assert_eq!(count_set(&g, 0, 0, 20, 20), 55, "regra top-left: hipotenusa excluida");
    assert_eq!(px(&g, 0, 0), 0x001F, "vertice superior esquerdo incluido");
    assert_eq!(px(&g, 9, 0), 0x001F);
    assert_eq!(px(&g, 10, 0), 0, "aresta direita/diagonal nao entra");
    assert_eq!(px(&g, 0, 10), 0, "aresta inferior nao entra");
}

#[test]
fn gpu_poligono_orientacao_nao_importa() {
    let mut a = Gpu::new();
    gp0(&mut a, &[0x2000_00FF, xy(0, 0), xy(10, 0), xy(0, 10)]);
    let mut b = Gpu::new();
    gp0(&mut b, &[0x2000_00FF, xy(0, 0), xy(0, 10), xy(10, 0)]); // sentido oposto
    assert_eq!(a.vram, b.vram);
}

#[test]
fn gpu_poligono_quad_cobre_exatamente_sem_sobreposicao() {
    let mut g = Gpu::new();
    // 0x28 = quad liso. Ordem em Z: v1(0,0) v2(8,0) v3(0,8) v4(8,8)
    gp0(&mut g, &[0x2800_00FF, xy(0, 0), xy(8, 0), xy(0, 8), xy(8, 8)]);
    assert_eq!(count_set(&g, 0, 0, 20, 20), 64);
    assert_eq!(px(&g, 7, 7), 0x001F);
    assert_eq!(px(&g, 8, 8), 0);
    assert_eq!(px(&g, 8, 0), 0);
}

#[test]
fn gpu_poligono_gouraud_interpola_cores() {
    let mut g = Gpu::new();
    // v1 vermelho, v2 verde, v3 azul. 0x30 = triangulo gouraud (6 words).
    gp0(
        &mut g,
        &[0x3000_00FF, xy(0, 0), 0x0000_FF00, xy(32, 0), 0x00FF_0000, xy(0, 32)],
    );
    let ch = |v: u16| ((v & 31), (v >> 5) & 31, (v >> 10) & 31);
    let (r, gr, b) = ch(px(&g, 0, 0));
    assert!(r >= 30 && gr <= 1 && b <= 1, "perto de v1 = vermelho: {r},{gr},{b}");
    let (r, gr, b) = ch(px(&g, 31, 0));
    assert!(gr >= 28 && r <= 2 && b <= 1, "perto de v2 = verde: {r},{gr},{b}");
    let (r, gr, b) = ch(px(&g, 0, 31));
    assert!(b >= 28 && r <= 1 && gr <= 2, "perto de v3 = azul: {r},{gr},{b}");
}

#[test]
fn gpu_poligono_texturizado_mapeia_uv_1_para_1() {
    let mut g = Gpu::new();
    // textura 16bpp em (0,0): texel(u,v) = (u + v*16) | 0x8000 (opaco, nao semitransparente)
    for v in 0..16u32 {
        for u in 0..16u32 {
            set(&mut g, u, v, ((u + v * 16) as u16) | 0x8000);
        }
    }
    // 0x25 = triangulo texturizado cru; tpage 16bpp (0x100) vai na 2a word de UV
    gp0(
        &mut g,
        &[
            0x2500_0000,
            xy(100, 100),
            0x0000_0000, // uv1 = (0,0), clut = 0
            xy(116, 100),
            (0x0100 << 16) | 16, // uv2 = (16,0), tpage = 16bpp
            xy(100, 116),
            16 << 8, // uv3 = (0,16)
        ],
    );
    for &(dx, dy) in &[(0u32, 0u32), (5, 2), (2, 9), (7, 7)] {
        let esperado = ((dx + dy * 16) as u16) | 0x8000;
        assert_eq!(px(&g, 100 + dx, 100 + dy), esperado, "texel ({dx},{dy})");
    }
    assert_eq!(g.draw_mode & 0x1FF, 0x100, "o poligono atualiza a tpage corrente");
}

#[test]
fn gpu_poligono_texel_zero_transparente_com_clut_4bpp() {
    let mut g = Gpu::new();
    let clut = setup_4bpp(&mut g); // texels da linha 0: idx 0,1,2,0
    for x in 50..54 {
        set(&mut g, x, 50, 0x1234);
    }
    // triangulo grande o bastante para cobrir u = 0..3 na linha v = 0
    gp0(
        &mut g,
        &[
            0x2500_0000,
            xy(50, 50),
            clut << 16,             // uv1=(0,0) + clut
            xy(58, 50),
            8,                      // uv2=(8,0), tpage 4bpp x=0
            xy(50, 58),
            0,                      // uv3=(0,0)
        ],
    );
    assert_eq!(px(&g, 50, 50), 0x1234, "u=0 -> idx 0 -> transparente");
    assert_eq!(px(&g, 51, 50), 0x7FFF, "u=1 -> idx 1");
    assert_eq!(px(&g, 52, 50), 0x001F, "u=2 -> idx 2");
    assert_eq!(px(&g, 53, 50), 0x1234, "u=3 -> idx 0 -> transparente");
}

#[test]
fn gpu_poligono_tamanhos_de_pacote_e_sem_desync() {
    assert_eq!(gp0_length(0x20, 0), 4);
    assert_eq!(gp0_length(0x24, 0), 7);
    assert_eq!(gp0_length(0x28, 0), 5);
    assert_eq!(gp0_length(0x2C, 0), 9, "quad texturizado liso = 9 words (antes: 8)");
    assert_eq!(gp0_length(0x30, 0), 6);
    assert_eq!(gp0_length(0x34, 0), 9);
    assert_eq!(gp0_length(0x38, 0), 8);
    assert_eq!(gp0_length(0x3C, 0), 12);
    assert_eq!(gp0_length(0x40, 0), 3);
    assert_eq!(gp0_length(0x50, 0), 4);
    assert_eq!(gp0_length(0x48, 0), usize::MAX);
    // 0x2C seguido de um fill: o fill tem que executar.
    let mut g = Gpu::new();
    gp0(
        &mut g,
        &[
            0x2C80_8080, xy(0, 0), 0, xy(8, 0), 0, xy(0, 8), 0, xy(8, 8), 0,
        ],
    );
    gp0(&mut g, &[0x0200_00FF, xy(0, 300), 16 | (1 << 16)]);
    assert!(g.gp0.is_empty(), "pacote ficou pela metade (desync)");
    assert_eq!(px(&g, 0, 300), 0x001F);
}

#[test]
fn gpu_linhas_simples_gouraud_e_polyline() {
    // linha horizontal 0x40: (10,10)->(20,10) = 11 pixels
    let mut g = Gpu::new();
    gp0(&mut g, &[0x4000_00FF, xy(10, 10), xy(20, 10)]);
    assert_eq!(count_set(&g, 0, 0, 40, 40), 11);
    assert_eq!(px(&g, 10, 10), 0x001F);
    assert_eq!(px(&g, 20, 10), 0x001F);
    assert_eq!(px(&g, 21, 10), 0);
    // diagonal (0,0)->(5,5) = 6 pixels
    let mut g = Gpu::new();
    gp0(&mut g, &[0x4000_00FF, xy(0, 0), xy(5, 5)]);
    assert_eq!(count_set(&g, 0, 0, 10, 10), 6);
    // gouraud 0x50: vermelho -> azul
    let mut g = Gpu::new();
    gp0(&mut g, &[0x5000_00FF, xy(0, 0), 0x00FF_0000, xy(31, 0)]);
    assert_eq!(px(&g, 0, 0) & 31, 31);
    assert_eq!((px(&g, 31, 0) >> 10) & 31, 31);
    // polyline 0x48 com terminador: (0,0)->(10,0)->(10,10)
    let mut g = Gpu::new();
    gp0(
        &mut g,
        &[0x4800_00FF, xy(0, 0), xy(10, 0), xy(10, 10), 0x5555_5555],
    );
    assert!(g.gp0.is_empty(), "o terminador deve fechar o pacote");
    assert_eq!(px(&g, 5, 0), 0x001F);
    assert_eq!(px(&g, 10, 5), 0x001F);
    assert_eq!(px(&g, 5, 5), 0);
    // e o proximo comando executa normalmente
    gp0(&mut g, &[0x0200_00FF, xy(0, 300), 16 | (1 << 16)]);
    assert_eq!(px(&g, 0, 300), 0x001F);
}

#[test]
fn gpu_poligono_respeita_area_de_desenho_e_offset() {
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE300_0000 | (5 << 10) | 5]); // area: x>=5, y>=5
    gp0(&mut g, &[0xE400_0000 | (9 << 10) | 9]); // ate (9,9)
    gp0(&mut g, &[0x2800_00FF, xy(0, 0), xy(20, 0), xy(0, 20), xy(20, 20)]);
    assert_eq!(px(&g, 4, 5), 0);
    assert_eq!(px(&g, 5, 5), 0x001F);
    assert_eq!(px(&g, 9, 9), 0x001F);
    assert_eq!(px(&g, 10, 9), 0);
    // offset de desenho (E5)
    let mut g = Gpu::new();
    gp0(&mut g, &[0xE500_0000 | 100 | (50 << 11)]);
    gp0(&mut g, &[0x2000_00FF, xy(0, 0), xy(4, 0), xy(0, 4)]);
    assert_eq!(px(&g, 100, 50), 0x001F);
    assert_eq!(px(&g, 0, 0), 0);
}

/// GPUREAD (0x1F801810) devolve os pixels pedidos pelo GP0 C0, 2 por palavra.
/// O tabuleiro le as paletas das casinhas assim (StoreImage pela CPU); antes a
/// porta devolvia 0 e as casinhas do jogador da vez ficavam transparentes.
#[test]
fn gpu_gpuread_devolve_pixels_do_store_image() {
    let mut g = Gpu::new();
    for i in 0..16u32 {
        set(&mut g, 48 + i, 245, 0x8000 | (i as u16) * 0x0421);
    }
    gp0(&mut g, &[0xC000_0000, xy(48, 245), (1 << 16) | 16]);
    for i in 0..8u32 {
        let w = g.read_gpuread();
        assert_eq!(w & 0xFFFF, (0x8000 | (2 * i) * 0x0421) as u32);
        assert_eq!(w >> 16, (0x8000 | (2 * i + 1) * 0x0421) as u32);
    }
    assert_eq!(g.read_gpuread(), 0, "depois do retangulo nao ha mais pixels");
}
