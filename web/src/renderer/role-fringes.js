// 原画中眼睛压住了脸线和刘海。按各自的发束走势，仅补齐被遮住的部分。
// 所有控制点和取色坐标都使用原画像素，眼睛偏移不会移动底图。
const painters = {
  gemini: geminiLids, claude: claudeLids, whale: whaleLids, zimi: zimiLids,
  qwen: qwenLids, glm: glmLids, grok: grokLids, minimax: minimaxLids,
};

export function paintRoleFace(ctx, id, right, sample) {
  const stroke = (path, color, width) => {
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.stroke(new Path2D(path));
  };
  const fill = (path, color, width) => {
    if (width) return stroke(path, color, width);
    ctx.fillStyle = color;
    ctx.fill(new Path2D(path));
  };
  const grad = (y0, y1, a, b, x0 = 0, x1 = 0) => {
    const g = ctx.createLinearGradient(x0, y0, x1, y1);
    g.addColorStop(0, a);
    g.addColorStop(1, b);
    return g;
  };
  const ramp = (x, y, u, v) => grad(y, v, sample(x, y), sample(u, v));
  painters[id](ctx, right, sample, { fill, stroke, grad, ramp });
}

function geminiLids(ctx, right, sample, { fill, stroke }) {
  const skin = sample(622, 767);
  const temple = right
    ? 'M896 672 C912 688 935 700 936 713 Q937 729 936 750'
    : 'M393 645 C379 670 377 709 378 742';
  const face = right
    ? 'H932 Q930 777 922.5 800 C884 886 697 862 718 736 L734 678 Q736 654 774 644 Q835 646 898 677 Z'
    : 'H382.5 V754 C389 842 594 853 579 705 L563 653 L509 631 Q445 631 391 655 Z';
  const side = right
    ? 'Q983 755 975 721 Q971 712 936 697 L935 704 Z'
    : 'Q375 698 358 699 Q348 684 363 666 L384 660 Z';
  ctx.save();
  ctx.lineCap = 'round';
  fill(temple + face, skin);
  fill(temple + side, right ? sample(974, 740) : sample(365, 660));
  const fringe = ctx.createLinearGradient(0, right ? 641 : 630, 0, right ? 719 : 695);
  const edge = ctx.createLinearGradient(0, right ? 641 : 630, 0, right ? 731 : 693);
  if (right) {
    fringe.addColorStop(0, sample(716, 642));
    fringe.addColorStop(1, sample(710, 702));
    edge.addColorStop(0, sample(777, 639));
    edge.addColorStop(1, sample(714, 731));
    const bang = 'M777 641 C766 688 760 743 715 731';
    fill('M714 733 C730 739 740 732 747 726 Q737 746 714 741 Z', sample(712, 737));
    fill(bang + 'L720 695 Q740 681 723 662 Q725 639 761 639 Z', fringe);
    stroke(bang, edge, 7);
    stroke('M742 643 Q744 666 754 688', sample(739, 637), 5);
    fill('M720 664 Q734 678 742 688 Q732 683 720 670 Z', sample(719, 663));
    fill('M931 697 L938 697 Q938 704 940 711 Z', sample(935, 694));
  } else {
    fringe.addColorStop(0, sample(538, 628));
    fringe.addColorStop(.55, sample(568, 665));
    fringe.addColorStop(1, skin);
    edge.addColorStop(0, sample(505, 629));
    edge.addColorStop(.65, sample(575, 653));
    edge.addColorStop(1, skin);
    const bang = 'M505 628 Q523 674 576 694';
    fill(bang + 'L573 650 Q574 629 505 628 Z', fringe);
    stroke(bang, edge, 7);
  }
  stroke(temple, right ? sample(936, 746) : sample(378, 716), 8.5);
  ctx.restore();
}

function claudeLids(ctx, right, sample, { fill, stroke }) {
  ctx.save();
  const temple = right
    ? 'M909 670 C936 702 954 709 934 795'
    : 'M396 649 C387 672 382 716 383 750';
  const cheek = right
    ? 'L928 794 C919 831 883 855 831 855 C760 855 715 810 729 736 Q766 676 783 642 Q850 641 898 668 L909 675 Z'
    : 'C394 795 431 819 483 819 C542 819 585 779 585 699 L515 630 Q454 629 402 652 L396 655 Z';
  const side = right
    ? 'L949 749 Q992 754 984 714 Q964 698 919 679 L909 675 Z'
    : 'L378 709 Q354 698 359 676 Q367 660 396 655 Z';
  ctx.lineCap = 'round';
  fill(temple + cheek, sample(622, 740));
  fill(temple + side, right ? sample(960, 750) : sample(365, 660));
  const ink = ctx.createLinearGradient(0, 640, 0, 726);
  if (right) {
    const bangs = 'M783.5 642 C774 677 754 737 726 736';
    fill(bangs + ' L729 651 L740 643 L783 644 Z', sample(752, 620));
    stroke('M741 639 Q745 673 754 704 Q733 685 724 666', sample(741, 646), 5.5);
    ink.addColorStop(0, sample(784, 636));
    ink.addColorStop(1, sample(719, 733));
    stroke(bangs, ink, 7.5);
    fill('M920 678 L945 686 L943 713 Z', sample(934, 670));
    stroke('M945 684 Q945 699 943 716', sample(946, 688), 7.5);
    stroke(temple, sample(941, 749), 9);
  } else {
    const bangs = 'M515 630 Q543 685 594 705';
    fill(bangs + ' Q581 675 576 632 Z', sample(544, 624));
    fill('M560 629 L576 629 Q579 648 585 676 Z', sample(570, 620));
    ink.addColorStop(0, sample(515, 629));
    ink.addColorStop(1, sample(587, 703));
    stroke(bangs, ink, 7.5);
    stroke(temple, sample(385, 705), 10);
  }
  ctx.restore();
}

function whaleLids(ctx, right, sample, { fill, stroke, ramp }) {
  ctx.save();
  const skin = sample(622, 767);
  if (!right) {
    const side = 'M395 642 C378 674 370 721 373 752';
    fill(side + ' L379 752 L385 763 C400 819 494 840 546 798 Q585 762 569 698 L504 625 Q446 626 409 643 L395 642 Z', skin);
    fill('M388 656 L355 664 Q347 678 357 698 L378 698 Z', ramp(362, 656, 364, 705));
    stroke('M399 634 C379 670 370 717 373 752', sample(373, 724, true), 9.3);
    const bang = 'M502 625 Q532 675 577 698';
    fill(bang + ' L573 702 Q526 672 497 626 Z', sample(717, 741));
    fill(bang + ' L569 657 L567 636 Q540 626 502 625 Z', ramp(521, 625, 575, 690));
    stroke('M500 621 Q532 675 579 699', ramp(501, 624, 566, 691), 6.5);
  } else {
    const side = 'M893 671 C918 696 937 708 937 741 Q938 786 918 830';
    fill(side + ' C841 871 736 867 717 770 L721 735 L770 642 Q825 635 881 672 L893 671 Z', skin);
    fill('M909 687 L938 696 Q983 712 969 745 L937 743 Q938 712 909 687 Z', ramp(954, 690, 960, 750));
    fill('M914 691 Q939 707 954 751 L939 741 Q935 704 914 691 Z', ramp(914, 680, 946, 749));
    fill('M914 687 Q928 694 934 687 L935 708 Z', sample(932, 689));
    stroke('M885 663 C914 694 937 708 937 741 C938 774 928 811 912 842', sample(936, 756, true), 9);
    const bang = 'M775 640 C768 677 758 716 736 739 Q728 739 713 735';
    fill(bang + ' L715 741 Q728 746 739 746 Q766 720 780 641 Z', sample(714, 740));
    fill(bang + ' L722 688 L723 643 L775 639 Z', ramp(722, 640, 722, 690));
    stroke('M776 636 C768 677 758 716 736 739 Q728 739 713 735', ramp(775, 640, 718, 737), 6);
    fill('M736 642 Q740 671 736 690 L722 670 L717 674 L740 701 Q746 673 742 642 Z', sample(719, 674));
  }
  ctx.restore();
}

function zimiLids(ctx, right, sample, { fill, stroke, grad }) {
  ctx.save();
  const area = right
    ? 'M724 653 Q749 633 833 652 Q890 663 912 675 L970 708 Q992 748 940 746 C940 774 934 798 925 822 Q898 824 883 832 C808 871 707 839 721 739 Z'
    : 'M354 676 Q392 644 463 634 Q518 627 574 638 L578 661 L579 706 C590 840 419 840 394 756 L380 745 L380 703 Q350 701 354 676 Z';
  const side = right
    ? 'M899 666 C927 694 935 698 935.5 746 Q936 793 919 828'
    : 'M390.5 645 C381 661 384 670 383.5 694 Q379 716 379.5 748';
  ctx.save();
  ctx.clip(new Path2D(area));
  ctx.fillStyle = sample(622, 767);
  ctx.fillRect(340, 610, 660, 260);
  if (right) {
    const fringe = 'M711 735 C749 752 758 701 782 634';
    fill(fringe + ' H700 Z', grad(660, 736, sample(724, 645), sample(711, 725)));
    fill(side + ' H987 V665 Z', grad(690, 744, sample(953, 678), sample(960, 750)));
    fill('M911 674 L936 685 L935 730 Z', sample(930, 676));
    ctx.restore();
    fill('M719 736 C749 746 754 700 778 634 H786 C761 702 751 755 719 740 Z', grad(644, 736, sample(778, 644, true), sample(718, 737)));
    stroke('M742 641 Q744 669 739 693 Q731 678 722 667', grad(645, 685, sample(740, 645), sample(731, 683)), 5);
    stroke('M936 686 Q937 693 935 726', grad(689, 710, sample(935, 686), sample(935, 749)), 6);
    const edge = grad(678, 825, sample(909, 677), sample(920, 825));
    edge.addColorStop(.45, sample(935, 752));
    stroke(side, edge, 9);
  } else {
    fill(side + ' H340 V645 Z', grad(669, 706, sample(359, 669), sample(373, 706)));
    stroke('M364 712 Q371 684 379 669', grad(678, 704, sample(359, 669), sample(365, 705)), 4);
    const fringe = 'M497 624 Q518 670 561 690 Q547 665 545 626';
    fill(fringe + ' Z', grad(630, 685, sample(520, 630), sample(563, 632)));
    fill('M544 620 Q547 668 591 687 Q570 668 573 625 Z', sample(559, 630));
    stroke('M573 635 Q574 660 583 676', grad(638, 674, sample(575, 630), sample(580, 674)), 4);
    stroke('M546 633 Q558 658 587 686', sample(545, 626), 4);
    ctx.restore();
    const ink = grad(630, 616, sample(500, 630, true), sample(545, 626), 500, 536);
    ink.addColorStop(.8, sample(617, 708));
    fill('M494 625 Q515 672 566 695 Q550 664 547 626 H543 Q545 662 556 685 Q522 668 500 624 Z', ink);
    stroke(side, grad(653, 694, sample(385, 653), sample(380, 715)), 9.5);
  }
  ctx.restore();
}

function qwenLids(ctx, right, sample, { fill, ramp }) {
  ctx.save();
  ctx.fillStyle = sample(622, 767);
  ctx.fill(new Path2D(right
    ? 'M731 659 Q732 641 762 645 C827 646 939 681 978 719 Q999 753 951 748 Q949 774 935 810 C919 849 868 856 793 846 C736 831 714 766 722 736 Q745 702 745 683 Q728 677 731 659 Z'
    : 'M357 684 C362 653 483 625 564 633 Q584 636 581 657 Q579 666 566 669 C610 742 561 824 479 818 Q404 816 387 743 L385 697 Q354 706 357 684 Z'));
  // 只在去眼层内续画鬓发和刘海，保留蒙版边缘原有的透明度。
  ctx.globalCompositeOperation = 'source-atop';
  if (right) {
    const side = 'M910 674 C949 710 946 714 946 749 C945 780 940 801 925 832';
    fill(side + ' H1000 V660 Z', ramp(948, 686, 954, 755));
    const lock = 'M964 684 Q962 724 958 761';
    fill(lock + ' H1000 V680 Z', ramp(980, 696, 975, 754));
    fill(lock, ramp(962, 697, 956, 761), 5.5);
    const contour = ramp(917, 680, 935, 810);
    contour.addColorStop(.53, sample(946, 749));
    fill(side, contour, 9.5);
    const bangs = 'M789 634 C773 688 753 723 734 734.5 Q710 732 694 723';
    fill(bangs + ' V630 Z', ramp(764, 642, 728, 728));
    fill('M747 631 Q750 665 744 688 L749 689 Q756 663 754 631 Z', ramp(751, 640, 748, 686));
    fill('M721 647 Q747 680 749 686 L748 690 Q737 678 720 656 Z', ramp(728, 659, 745, 684));
    fill(bangs, ramp(786, 642, 722, 733), 7);
  } else {
    const side = 'M395 645 C378 678 392 665 386 703 Q381 725 383 748';
    fill(side + ' H340 V642 Z', ramp(372, 656, 376, 700));
    fill('M369 704 Q375 689 385 683', ramp(372, 656, 371, 699), 7);
    fill(side, ramp(391, 652, 386, 699), 10);
    const bangs = 'M510 620 C523 654 539 650 571 665 Q587 689 608 700';
    fill(bangs + ' V618 Z', ramp(540, 631, 585, 671));
    fill('M555 621 Q560 649 572 665', ramp(556, 630, 574, 670), 5);
    fill(bangs, ramp(515, 630, 574, 670), 7.5);
  }
  ctx.restore();
}

function glmLids(ctx, right, sample, { fill, ramp }) {
  ctx.save();
  const face = sample(622, 767);
  if (right) {
    fill('M740 654 Q783 631 903 679 Q938 706 938 754 Q936 780 921 820 C870 883 701 860 721 733 Q729 700 744 686 Z', face);
    // 右侧刘海的两处发尖。
    fill('M725 657 Q745 650 778.5 643 Q767 674 747 695 Q735 680 725 661 Z', ramp(775, 638, 724, 736));
    fill('M724 651 Q744 643 771 642 Q760 669 747 686 Q735 671 726 652', ramp(746, 640, 744, 681));
    fill('M717 732 L732 707 L744 744 Q729 743 717 741 Z', sample(721, 741));
    fill('M715 731 L729 698 Q735 720 744 741 Q729 740 715 737 Z', sample(719, 736));
    fill('M710 729 L724 693 L737 735 Q726 735 715 732', ramp(708, 690, 713, 726));
    // 右鬓的发际线、分缝和外侧发丝。
    fill('M902 677 Q981 707 976 734 Q972 755 939 750 Q938 709 902 677', ramp(949, 693, 948, 748));
    fill('M975 721 Q973 734 967 749 L972 749 Q977 736 981 721 Z', sample(971, 744));
    fill('M922 680 L927 681 Q930 696 930 715 L923 706 Z', sample(921, 692));
    fill('M927 684 Q931 700 930 716 L938 735 Q936 700 934 684 Z', sample(931, 686));
    fill('M937 687 Q939 705 937 723 L942 735 Q942 705 943 687 Z', sample(939, 694));
    fill('M895 675 C922 707 934 708 933 754 Q932 785 922 819 L928 819 Q939 783 942 753 C943 715 931 706 905 675 Z', sample(937, 749));
  } else {
    fill('M384 655 Q427 635 506 630 L560 642 L579 719 C579 809 491 858 410 792 Q385 773 379 753 Q370 724 384 686 Z', face);
    fill('M562 638 Q576 648 572 662 L565 665 Z', ramp(568, 639, 571, 666));
    fill('M497 630 Q526 683 587 712 Q569 678 566 631 Z', ramp(501, 630, 578, 705));
    fill('M506 630 Q534 677 577 702 Q561 663 560 630 Z', ramp(530, 630, 570, 693));
    // 左鬓和脸线在眼角上方相交。
    fill('M385 652 Q349 671 353 690 Q357 700 373 697 L385 682 Z', ramp(360, 648, 357, 700));
    fill('M382 652 Q373 674 367 699 L374 700 L376 695 Q367 722 372 752 L381 752 Q375 726 390.5 652 Z', ramp(386, 650, 374, 731));
  }
  ctx.restore();
}

function grokLids(ctx, right, sample, { fill, stroke }) {
  ctx.save();
  ctx.lineCap = 'round';
  const skin = sample(622, 767), hair = sample(625, 649);
  if (right) {
    fill('M726 648 Q808 633 893 677 L946 721 L919 746 C915 886 706 886 716 736 Z', skin);
    const fringe = 'M769.6 643 C759 693 743 744 714 735';
    fill(fringe + 'L712 727 L716 668 Q719 641 736 646 Z', hair);
    const edge = ctx.createLinearGradient(0, 657, 0, 736);
    edge.addColorStop(0, sample(769, 644));
    edge.addColorStop(1, sample(715, 735));
    fill('M733.5 644 Q738 667 732 683 L717 664 L715 669 L733 696 Q745 680 740 644 Z', sample(737, 644));
    fill('M710 739 Q733 745 744 720 Q731 746 710 742 Z', sample(713, 740));
    stroke(fringe, edge, 6.5);
    const temple = 'M889 670.8 C916 699 934 701 932.6 748';
    fill(temple + 'Q977 754 971 726 Q967 710 929 690 Z', sample(957, 754));
    fill('M919 683 Q926 700 932 719 L932 685 Z', sample(921, 678));
    stroke('M932.6 687 V735', sample(932, 685), 6.7);
    stroke(temple, sample(933, 742), 7);
  } else {
    fill('M366 665 Q442 616 534 631 Q568 626 570 649 L570 733 C552 854 394 848 387 729 L389 706 L378 707 L371 691 Z', skin);
    const temple = 'M387 648 C376 665 381 681 375.6 707.5';
    fill(temple + 'Q342 706 351 677 Q355 666 386 648 Z', sample(371, 657));
    fill('M364 658 Q362 679 366 705 Q364 710 352 708 Q347 684 351 664 Z', sample(355, 660));
    const edge = ctx.createLinearGradient(0, 647, 0, 676);
    edge.addColorStop(0, sample(386, 649));
    edge.addColorStop(1, sample(376, 707));
    fill('M383.7 646.5 C372 664 377 681 370.8 710 L379.2 711 C385 681 380 666 390.2 649.8 Z', edge);
    fill('M504 625 Q531 675 573 692 Q570 674 570 650 Q569 628 552 629 Z', hair);
    fill('M500 625 C519 665 549 687 574 693 C545 679 522 652 507 625 Z', sample(506, 630));
  }
  ctx.restore();
}

function minimaxLids(ctx, right, sample, { fill, grad }) {
  const skin = sample(622, 767);
  ctx.save();
  if (right) {
    fill('M777 642 Q847 650 912 681 L934 697 L934 744 L925 747 C921 879 709 880 718 731 L729 731 Q759 698 777 642 Z', skin);
    fill('M717 729 Q727 680 728 643 Q750 639 777 642 Q759 698 729 732 Z',
      grad(644, 731, sample(752, 640), sample(720, 725)));
    fill('M716 729 Q724 731 728 731 C749 709 765 672 774 640 L781 640 C771 674 752 714 730 735 Q725 736 716 733 Z',
      grad(642, 728, sample(778, 640, true), sample(710, 730)));
    fill('M742 639 Q745 674 753 684 Q751 651 748 639 Z',
      grad(640, 680, sample(744, 635), sample(728, 680)));
    fill('M722 666 Q733 699 745 710 L747 704 Q734 690 727 666 Z', sample(728, 680));
    fill('M934 694 C974 707 991 747 934 744 Z',
      grad(700, 742, sample(952, 699), sample(949, 748)));
    fill('M938 688 Q937 693 933 699 L937 711 Q941 697 943 688 Z', sample(942, 681));
    fill('M907 677 Q916 686 930 699 Q931 721 929 748 L937 748 Q940 719 938 695 Q926 686 916 676 Z',
      grad(681, 740, sample(911, 676, true), sample(934, 744, true)));
  } else {
    fill('M382 658 Q441 624 508 628 Q534 670 579 690 L581 706 C587 839 390 858 389 722 L385 699 H379 Q384 680 382 655 Z', skin);
    fill('M508 628 Q546 626 574 632 L575 665 L579 690 Q534 670 508 628 Z',
      grad(630, 690, sample(540, 630), sample(580, 685)));
    fill('M503 626 Q528 670 579 692 L579 688 Q535 666 511 626 Z',
      grad(629, 690, sample(509, 629, true), sample(576, 690)));
    fill('M572 631 Q570 666 583 682 Q576 665 577 631 Z',
      grad(631, 680, sample(575, 631), sample(583, 680)));
    fill('M553 628 Q558 648 566 661 Q561 644 558 628 Z', sample(553, 625));
    fill('M382 655 C352 664 339 702 379 699 Q384 680 382 655 Z',
      grad(653, 702, sample(352, 655), sample(365, 701)));
    fill('M373 649 Q374 658 377 664 L380 665 L378 649 Z', sample(375, 652));
    fill('M379 654 C373 669 380 678 374 700 L383 700 C389 679 381 668 386 654 Z',
      grad(653, 693, sample(382, 652, true), sample(379, 702, true)));
  }
  ctx.restore();
}
